//! A specialist's exam at the integration head (docs/design/specialists.md §3.3), read through git and never from a
//! working copy: one reader for the brief lint (BR010, BR011) and the engine's contract block (§3.5), so both see
//! the same items of the same commit.
//!
//! An exam that cannot be used reads as no exam: not a regular file spelled `specialists/<id>/proof/exam.toml`
//! (a link, a directory, a submodule), over [`EXAM_MAX_BYTES`], one that does not parse
//! (`caster_formats::exam::parse`, strict), or git failing. The readers then go on without it, and the merge refuses
//! what needed it (`EXAM_INVALID`, the proof gates).

use crate::site::git_raw;
use caster_contracts::proof::{Exam, ExamItem};
use caster_core::config::is_specialist_id;
use caster_formats::exam;
use caster_op::Ctx;
use std::path::Path;

/// The largest exam read: 256 KiB, as a specialist's canon file.
pub const EXAM_MAX_BYTES: u64 = 256 * 1024;

/// The path of the specialist `id`'s exam: `specialists/<id>/proof/exam.toml`.
pub fn exam_path(id: &str) -> String {
    format!("specialists/{id}/proof/exam.toml")
}

/// The exam of the specialist `id` at `commit`, read with git in `root` (a checkout of the repository): the blob of
/// a regular file (mode `100644` or `100755`) at exactly [`exam_path`], of at most [`EXAM_MAX_BYTES`], that parses.
/// `None` for anything else (module docs), and for an `id` that is no specialist ID (`[a-z][a-z0-9-]{0,31}`).
pub fn exam_at(ctx: &Ctx, root: &Path, commit: &str, id: &str) -> Option<Exam> {
    if !is_specialist_id(id) || commit.is_empty() || commit.starts_with('-') {
        return None;
    }
    let path = exam_path(id);
    let listed = git_raw(
        ctx,
        root,
        &[
            "--literal-pathspecs",
            "ls-tree",
            "-l",
            "-z",
            "--full-tree",
            commit,
            "--",
            &path,
        ],
    )
    .ok()
    .filter(|o| o.success())?;
    let (meta, at) = listed.stdout.split('\0').find(|e| !e.is_empty())?.split_once('\t')?;
    let meta: Vec<&str> = meta.split_whitespace().collect();
    let [mode, "blob", object, size] = meta.as_slice() else {
        return None;
    };
    if at != path || !matches!(*mode, "100644" | "100755") || size.parse::<u64>().map_or(true, |n| n > EXAM_MAX_BYTES) {
        return None;
    }
    let text = git_raw(ctx, root, &["cat-file", "blob", object])
        .ok()
        .filter(|o| o.success())?
        .stdout;
    exam::parse(&text).ok()
}

/// The items `class` requires in the exam of the specialist `id` at `commit` ([`exam_at`],
/// `caster_formats::exam::required`), in the class's order, each with its definition. `None` when there is no usable
/// exam, the exam has no such class, or the class names an item the exam does not define as `<id>.<name>`.
pub fn required_at(ctx: &Ctx, root: &Path, commit: &str, id: &str, class: &str) -> Option<Vec<(String, ExamItem)>> {
    let exam = exam_at(ctx, root, commit, id)?;
    let items = exam::required(&exam, id, class.trim())?;
    Some(
        items
            .into_iter()
            .map(|(name, item)| (name.to_string(), item.clone()))
            .collect(),
    )
}
