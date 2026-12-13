//! A specialist's exam at the integration head (docs/design/specialists.md §3.3), read through git and never from a
//! working copy: one reader for the brief lint (BR010, BR011) and the engine's contract block (§3.5), so both see
//! the same items of the same commit.
//!
//! An exam that cannot be used reads as no exam: not a regular file spelled `specialists/<id>/proof/exam.toml`
//! (a link, a directory, a submodule), over [`EXAM_MAX_BYTES`], one that does not parse
//! (`caster_formats::exam::parse`, strict), or git failing. The readers then go on without it, and the merge refuses
//! what needed it (`EXAM_INVALID`, the proof gates).
//!
//! [`lane_problems`] is `lane commit`'s reading of the proof files a lane changes: what the merge refuses in them
//! whatever the owner allows, caught where the lane can still fix it.

use crate::site::{Site, git_raw};
use caster_contracts::proof::{Exam, ExamItem, Receipt};
use caster_core::config::is_specialist_id;
use caster_core::proof::{new_noise_floors, noise_floor_problem};
use caster_formats::{exam, rubric};
use caster_io::receipts::Receipts;
use caster_op::Ctx;
use std::path::Path;

pub use caster_formats::exam::{EXAM_MAX_BYTES, exam_path};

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

/// What the merge refuses, whatever the owner allows, in the proof files the staged index of the lane worktree `top`
/// changes against its fork point from the integration branch (docs/design/specialists.md §7.6): for a specialist
/// of the config at the integration head, `specialists/<id>/proof/` then, spelled exactly,
///
/// - `exam.toml` that does not parse or lint against that config (`EXAM_INVALID` at the merge), or a noise floor new
///   against the integration head's exam that cites no receipt the ledger holds and its proof step backs, measuring
///   the item vary ([`noise_floor_problem`], the ratchet's own reading; `RATCHET`, never loosened);
/// - `rubric.toml` that does not parse ([`rubric::FORMAT`] says what it should hold), an item it adds or changes
///   against the integration head's rubric that does not lint ([`rubric::lint_changed`]), or a golden such an item
///   names that is a file neither in the index nor at the integration head (`RATCHET`, never loosened);
/// - `mutants.toml` that does not parse ([`exam::MUTANTS_FORMAT`]; `RATCHET`, never loosened).
///
/// Each problem reads `<path>: <why>`. What a loosening can lift (a weakened item, a changed rubric question) is the
/// merge's alone, and so is every other path. Nothing is judged here, and the merge alone judges, when git cannot
/// give the integration branch, the fork point or the files, or the integration head's config (or, for a noise
/// floor, its exam or the ledger's receipts) cannot be read: a lane that changes no proof file never meets this check.
pub(crate) fn lane_problems(site: &Site, top: &Path) -> Vec<String> {
    let ctx = site.ctx;
    let branch = site.branch_ref();
    let text =
        |args: &[&str]| -> Option<String> { git_raw(ctx, top, args).ok().filter(|o| o.success()).map(|o| o.stdout) };
    let Some(base) = text(&["merge-base", "HEAD", &branch]).map(|s| s.trim().to_string()) else {
        return Vec::new();
    };
    if base.is_empty() {
        return Vec::new();
    }
    let Some(names) = text(&[
        "diff",
        "--cached",
        "--name-only",
        "-z",
        "--no-renames",
        "--diff-filter=AM",
        &base,
        "--",
        "specialists/",
    ]) else {
        return Vec::new();
    };
    // `specialists/<id>/proof/<file>`, spelled exactly, for the three files read here.
    let paths: Vec<(&str, &str, &str)> = names
        .split('\0')
        .filter_map(|path| match path.split('/').collect::<Vec<_>>().as_slice() {
            [
                "specialists",
                id,
                "proof",
                file @ ("exam.toml" | "rubric.toml" | "mutants.toml"),
            ] if is_specialist_id(id) => Some((path, *id, *file)),
            _ => None,
        })
        .collect();
    if paths.is_empty() {
        return Vec::new();
    }
    // The config the merge lints an exam against: the one committed at the integration head.
    let Ok((cfg, _)) = site.committed_cfg() else {
        return Vec::new();
    };
    let show = |rev: &str| text(&["cat-file", "blob", rev]);
    let exists = |rev: &str| text(&["cat-file", "-e", rev]).is_some();
    // The receipts that count, read once when a noise floor needs them; `Some(None)` when they cannot be read.
    let mut receipts: Option<Option<Vec<Receipt>>> = None;
    let mut out = Vec::new();
    for (path, id, file) in paths {
        if !cfg.specialists.contains_key(id) {
            continue;
        }
        let Some(now) = show(&format!(":{path}")) else {
            continue;
        };
        let found: Vec<String> = match file {
            "exam.toml" => match exam::parse(&now) {
                Err(e) => vec![format!("does not parse: {e}")],
                Ok(x) => {
                    let mut found: Vec<String> = caster_core::proof::lint(&x, &cfg, id)
                        .iter()
                        .map(ToString::to_string)
                        .collect();
                    // The noise floors new against the integration head's exam (absent reads as empty; one that
                    // cannot be read leaves them to the merge), each against the receipts that count.
                    let head = if exists(&format!("{branch}:{path}")) {
                        show(&format!("{branch}:{path}")).and_then(|t| exam::parse(&t).ok())
                    } else {
                        Some(Exam::default())
                    };
                    let cited = head.map(|old| new_noise_floors(&old, &x)).unwrap_or_default();
                    if !cited.is_empty() && receipts.is_none() {
                        receipts = Some(
                            Receipts::read(site.ops_dir())
                                .ok()
                                .map(|r| r.all().cloned().collect::<Vec<Receipt>>()),
                        );
                    }
                    if let Some(Some(receipts)) = &receipts {
                        for (item, metric, c) in cited {
                            if let Some(problem) = noise_floor_problem(&c, &item, receipts) {
                                found.push(format!(
                                    "{item}: threshold {metric}'s noise floor {c} {problem} (a threshold needs no \
                                     noise floor: drop it, or cite <slice>@<sha8> of a proof receipt, the lane head \
                                     its proof step measured, whose runs of the item varied)"
                                ));
                            }
                        }
                    }
                    found
                }
            },
            "rubric.toml" => match rubric::parse(&now) {
                Err(e) => vec![format!("does not parse: {e} ({})", rubric::FORMAT)],
                Ok(new) => {
                    // The integration head's rubric, as the merge compares with it; one that cannot be read leaves
                    // every item judged (the merge refuses that change anyway, for the owner to fix the head's).
                    let old = show(&format!("{branch}:{path}"))
                        .and_then(|t| rubric::parse(&t).ok())
                        .unwrap_or_default();
                    let mut found: Vec<String> = rubric::lint_changed(&old, &new, id)
                        .iter()
                        .map(|f| format!("rubric {f}"))
                        .collect();
                    for n in rubric::changed(&old, &new) {
                        let golden = new.item[n].golden.trim();
                        if golden.is_empty() || !rubric::golden_ok(golden) {
                            continue;
                        }
                        let file = format!("specialists/{id}/proof/{golden}");
                        if !exists(&format!(":{file}")) && !exists(&format!("{branch}:{file}")) {
                            found.push(format!(
                                "rubric item {}: its golden {golden} is no file in the lane or on {}",
                                caster_io::text::one_line(new.item[n].id.trim(), 80),
                                site.branch()
                            ));
                        }
                    }
                    found
                }
            },
            "mutants.toml" => match exam::parse_mutants(&now) {
                Err(e) => vec![format!("does not parse: {e} ({})", exam::MUTANTS_FORMAT)],
                Ok(_) => Vec::new(),
            },
            _ => continue,
        };
        out.extend(found.into_iter().map(|f| format!("{path}: {f}")));
    }
    out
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
