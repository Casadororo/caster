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
//! **`REBASELINE_PENDING`** (§6.5): an item the plan entry rebaselines ran in report mode, its runs counting toward
//! nothing and its evidence a candidate golden. Once every run that counts passed, each such item needs a run in the
//! receipt that stands (`caster_core::proof::rebaseline_unrun`, else `PROOF_MISSING`: there is nothing to accept), and
//! then the owner's accept of the lane head (`caster_core::owner::accepted_rebaseline`): bound to the commit of the
//! slice's latest `REBASELINE_PENDING` refusal while it is the one judged, that refusal recorded after that receipt and
//! the accept after the refusal, so a new lane commit or a proof job that runs again needs a new refusal and accept.
//! Without it the merge refuses `REBASELINE_PENDING`, recorded at the lane head, the commit the owner's
//! `caster baseline accept <ID> <sha8>` binds to. Only the plan entry says which items wait, never the receipt's mark.

use crate::repo::Repo;
use caster_contracts::config::ProjectConfig;
use caster_contracts::ledger::LedgerLine;
use caster_contracts::proof::{Exam, Receipt};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{CharterScope, is_specialist_id};
use caster_core::proof::{ProofLine, Selection, rebaseline_unrun, select, shortfall, stale};
use caster_formats::exam::{EXAM_MAX_BYTES, exam_path as exam_file};
use caster_io::gitx::Git;
use caster_io::receipts::{Receipts, Standing, blocked};
use caster_io::text::one_line;
use std::collections::BTreeMap;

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

/// The `EXAM_INVALID` refusal of slice `id` for `bad`. No Allow lifts it, so it names no `allow-protected` command:
/// the slice fixes its exam, or the owner changes `caster.toml` on the integration branch first.
pub(crate) fn refusal(id: &str, bad: &[BadExam]) -> CasterError {
    CasterError::new(
        ErrorCode::ExamInvalid,
        format!(
            "{id} changes an exam that cannot be used (R-PROOF-02), read against caster.toml at the integration \
             branch's head: {}. No allow-protected act lifts this: fix the exam in {id}, or the owner changes \
             caster.toml on the integration branch first",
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
}

/// The proof of a slice judged at the integration head: what the receipts say, the exams whose items it selects
/// (what a `merge.refused` line records), and the older integration head a receipt that no longer stands was measured
/// on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Judged {
    pub proven: Proven,
    pub exams: Vec<String>,
    pub measured_on: String,
}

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
/// (`caster_state::proof::selection_of`). The review packet reads it too, for the items the diff affects and the
/// rubrics it asks.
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
    Ok(select(cfg, exams, &paths, &entry.class, &entry.rebaseline, &lines))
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
    let (mut out, receipt) = judged(repo, cfg, receipts, id, head, lane, &entry)?;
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
        (Proven::Passed, Some(r)) if !caster_core::owner::accepted_rebaseline(events, id, lane, &r) => {
            out.proven = Proven::Pending(entry.rebaseline.clone());
        }
        // Accepted; or a receipt that no longer stands is run again first: its candidates are not the ones to accept.
        _ => {}
    }
    Ok(out)
}

/// [`judge`] without report mode: the selection at the pair for the plan entry `entry`, the runs of its `rebaseline`
/// items left out of what the receipt must pass, and the receipt that stands when one was judged.
fn judged(
    repo: &Repo,
    cfg: &ProjectConfig,
    receipts: &Receipts,
    id: &str,
    head: &str,
    lane: &str,
    entry: &Planned,
) -> Result<(Judged, Option<Receipt>), CasterError> {
    let mut out = Judged {
        proven: Proven::Passed,
        exams: Vec::new(),
        measured_on: String::new(),
    };
    let exams = exams_at(&repo.git, head)?;
    if exams.is_empty() {
        return Ok((out, None));
    }
    let sel = selection(repo, cfg, &exams, id, head, lane, entry)?;
    if sel.is_empty() {
        return Ok((out, None));
    }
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
                return Ok((out, None));
            }
            receipt
        }
        _ => {
            let n = sel.runs.len() + sel.refused.len();
            out.proven = Proven::Missing(vec![format!(
                "no proof.ran receipt the engine recorded counts for this lane head ({n} selected run{})",
                if n == 1 { "" } else { "s" }
            )]);
            return Ok((out, None));
        }
    };
    // The runs of a rebaselined item count toward nothing here: [`judge`] asks for the owner's accept instead.
    let report = |item: &str| entry.rebaseline.iter().any(|r| r == item.trim());
    let mut counted = sel.clone();
    counted.runs.retain(|r| !report(&r.item));
    let mut measured = receipt.clone();
    measured.items.retain(|i| !report(&i.item));
    let short = shortfall(&counted, &measured);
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
    Ok((out, Some(receipt.clone())))
}

fn sha8(sha: &str) -> String {
    sha.trim().chars().take(8).collect()
}

/// The reasons of a proof refusal, the first [`SHOWN`] in full, apart by `; `.
pub(crate) fn reasons(why: &[String]) -> String {
    let mut s = why.iter().take(SHOWN).map(|w| shown(w)).collect::<Vec<_>>().join("; ");
    if why.len() > SHOWN {
        s.push_str(&format!("; and {} more", why.len() - SHOWN));
    }
    s
}

/// The `PROOF_MISSING`, `PROOF_STALE` or `REBASELINE_PENDING` refusal of slice `id` at its lane head `lane` on the
/// integration head `head`; none when its proof passed. No Allow lifts any: only the engine's proof step records a
/// receipt, and only the owner's accept of the refused commit lifts `REBASELINE_PENDING`.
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
        Proven::Passed => None,
    }
}
