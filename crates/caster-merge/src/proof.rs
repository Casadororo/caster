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
//! ratchet's. An exam that an owner change of `caster.toml` makes invalid
//! is the integration head's exam, checked where it is read.

use crate::repo::Repo;
use caster_contracts::config::ProjectConfig;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::CharterScope;
use caster_io::text::one_line;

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
