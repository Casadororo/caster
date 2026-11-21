//! The mechanical steps of docs/design/engine.md §3.1: no model, only ops run in-process through the registry and
//! git. Each returns its one-line result, or the error that fails the step.

use caster_contracts::flow::{LaneSetupOutput, MergeResult, MergeStage, PushResult};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::proc::{EnvPolicy, Output, RunOpts};
use caster_op::{Ctx, ProjectHandle, Registry, is_within, same_path};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// How long one git call of a mechanical step may take.
const GIT_TIMEOUT: Duration = Duration::from_secs(300);

/// The branch of a slice's lane: `lane/<ID>`.
pub fn lane_branch(id: &str) -> String {
    format!("lane/{id}")
}

/// Where the engine makes lane worktrees: `[engine] worktrees` (`{project}` the project ID) relative to the main
/// checkout, cleaned of `.` and `..`.
pub fn worktrees_dir(p: &ProjectHandle) -> PathBuf {
    let raw = p.config.engine.worktrees.trim().replace("{project}", &p.id);
    let raw = if raw.is_empty() {
        format!("../{}-lanes", p.id)
    } else {
        raw
    };
    let joined = p.main_root.join(raw);
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// A slice's lane worktree: `<worktrees>/<ID>`, unchecked (see [`checked_lane_dir`]).
pub fn lane_dir(p: &ProjectHandle, id: &str) -> PathBuf {
    worktrees_dir(p).join(id)
}

/// Whether a slice ID can name a lane dir: not empty, and exactly one plain path component (no separator, no `.`
/// or `..`, no drive or root), so `<worktrees>/<ID>` is a direct child of the worktrees dir.
pub fn lane_id_ok(id: &str) -> bool {
    let mut parts = Path::new(id).components();
    !id.trim().is_empty()
        && id.trim() == id
        && !id.contains(['/', '\\', ':'])
        && matches!(parts.next(), Some(Component::Normal(c)) if c == std::ffi::OsStr::new(id))
        && parts.next().is_none()
}

/// A slice's lane worktree, checked: the ID must pass [`lane_id_ok`], the dir must be a direct child of the
/// worktrees dir (never that dir itself), and it must not hold the main checkout.
pub fn checked_lane_dir(p: &ProjectHandle, id: &str) -> Result<PathBuf, CasterError> {
    if !lane_id_ok(id) {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!("{id:?} cannot name a lane dir: a slice ID must be one plain path component"),
        ));
    }
    let base = worktrees_dir(p);
    let dir = base.join(id);
    if dir.parent() != Some(base.as_path()) || same_path(&dir, &base) || is_within(&p.main_root, &dir) {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!(
                "the lane dir {} is not a dir of its own under [engine] worktrees ({})",
                fwd(&dir),
                fwd(&base)
            ),
        ));
    }
    Ok(dir)
}

fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Runs an op through the registry and reads its data as `T`.
pub(crate) fn op<T: DeserializeOwned>(reg: &Registry, ctx: &Ctx, name: &str, input: Value) -> Result<T, CasterError> {
    let out = reg.run_json(ctx, name, input)?;
    serde_json::from_value(out.json).map_err(|e| {
        CasterError::new(
            ErrorCode::Internal,
            format!("the output of {name} does not read back: {e}"),
        )
    })
}

/// Runs git in `dir` with exactly the context's environment (the engine's own, or a test's).
pub(crate) fn git(ctx: &Ctx, dir: &Path, args: &[&str]) -> Result<Output, CasterError> {
    let opts = RunOpts {
        cwd: Some(dir.to_path_buf()),
        timeout: Some(GIT_TIMEOUT),
        env: EnvPolicy::Clear {
            keep: Vec::new(),
            set: ctx.env.vars.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        },
        stdin: None,
    };
    caster_io::proc::run("git", args, &opts)
}

/// Git that must succeed; returns its trimmed stdout.
pub(crate) fn git_ok(ctx: &Ctx, dir: &Path, args: &[&str]) -> Result<String, CasterError> {
    let out = git(ctx, dir, args)?;
    if out.success() {
        return Ok(out.stdout.trim().to_string());
    }
    let why = out
        .stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("failed")
        .trim()
        .to_string();
    Err(CasterError::new(
        ErrorCode::GitFailed,
        format!("git {}: {why}", args.first().copied().unwrap_or_default()),
    ))
}

/// Whether the slice's `lane/<ID>` branch exists in the repository of `root`.
pub fn branch_exists(ctx: &Ctx, root: &Path, id: &str) -> bool {
    let branch = format!("refs/heads/{}", lane_branch(id));
    git(ctx, root, &["rev-parse", "--verify", "--quiet", &branch]).is_ok_and(|o| o.success())
}

fn sha7(s: &str) -> &str {
    &s[..s.len().min(7)]
}

/// `push`: the op, with its gate pass, attested private origin and non-agent caller checks.
pub fn push(reg: &Registry, ctx: &Ctx) -> Result<String, CasterError> {
    let r: PushResult = op(reg, ctx, "push", json!({}))?;
    Ok(if r.pushed {
        format!("pushed {}..{} to {}/{}", sha7(&r.from), sha7(&r.to), r.remote, r.branch)
    } else {
        format!("{}/{} already at {}", r.remote, r.branch, sha7(&r.to))
    })
}

/// A clean merge: `merge stage`, and `merge finish` when no finding is decided `fix`. A merge already staged (the
/// owner's, or one left behind) fails the step untouched: the engine never finishes nor aborts a stage it did not
/// make. A stage this step made is aborted on anything else, so the main checkout is left as it was: a merge with
/// FIX items or a conflict is a fix step's (E3).
pub fn merge(reg: &Registry, ctx: &Ctx, id: &str, title: &str) -> Result<String, CasterError> {
    let p = ctx.project()?;
    if id.trim().is_empty() {
        return Err(CasterError::new(ErrorCode::Usage, "a merge step needs a slice"));
    }
    if let Some(held) = caster_merge::merge::read_lock(&p.ops_dir)? {
        let who = if held.id.trim().is_empty() {
            "a slice"
        } else {
            held.id.as_str()
        };
        return Err(CasterError::new(
            ErrorCode::RunActive,
            format!("a merge of {who} is already staged; finish or abort it"),
        ));
    }
    // No merge was staged before: a merge lock for `id` from here on is this step's own stage.
    let ops = p.ops_dir.clone();
    let abort = || {
        let ours = caster_merge::merge::read_lock(&ops)
            .ok()
            .flatten()
            .is_some_and(|l| l.id == id);
        if ours {
            let _ = reg.run_json(ctx, "merge.abort", json!({ "id": id }));
        }
    };
    let staged: MergeStage = match op(reg, ctx, "merge.stage", json!({ "id": id })) {
        Ok(s) => s,
        Err(e) => {
            abort();
            return Err(e);
        }
    };
    if !staged.fix_list.is_empty() {
        abort();
        let n = staged.fix_list.len();
        return Err(CasterError::new(
            ErrorCode::ReviewUndecided,
            format!(
                "{n} finding{} decided fix: not a clean merge; a fix step merges {id}",
                if n == 1 { "" } else { "s" }
            ),
        ));
    }
    let mut input = json!({ "id": id });
    if !title.trim().is_empty() {
        input["summary"] = json!(title.trim());
    }
    let merged: MergeResult = match op(reg, ctx, "merge.finish", input) {
        Ok(m) => m,
        Err(e) => {
            abort();
            return Err(e);
        }
    };
    Ok(format!("merged at {}: {}", sha7(&merged.sha), merged.subject))
}

/// A lane's worktree on launch: `git worktree add <worktrees>/<ID> -b lane/<ID> <integration>` (or the branch's
/// existing worktree, after an earlier attempt), then `lane setup --id <ID>`. Returns the worktree.
pub fn worktree(reg: &Registry, ctx: &Ctx, id: &str) -> Result<(PathBuf, String), CasterError> {
    let p = ctx.project()?;
    let root = p.main_root.clone();
    let dir = checked_lane_dir(p, id)?;
    let branch = lane_branch(id);
    let base = p.config.git.integration_branch.trim().to_string();
    let dir_text = dir.to_string_lossy().replace('\\', "/");
    if dir.exists() {
        let on = git(ctx, &dir, &["rev-parse", "--abbrev-ref", "HEAD"])?;
        if !(on.success() && on.stdout.trim() == branch) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("{dir_text} exists and is not the worktree of {branch}; move it away"),
            ));
        }
    } else {
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                CasterError::new(
                    ErrorCode::Io,
                    format!("cannot create {}: {}", parent.display(), e.kind()),
                )
            })?;
        }
        let known = git(
            ctx,
            &root,
            &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")],
        )?;
        if known.success() {
            git_ok(ctx, &root, &["worktree", "add", &dir_text, &branch])?;
        } else {
            git_ok(ctx, &root, &["worktree", "add", "-b", &branch, &dir_text, &base])?;
        }
    }
    let head = git_ok(ctx, &dir, &["rev-parse", "HEAD"])?;
    let set: LaneSetupOutput = op(reg, ctx, "lane.setup", json!({ "dir": dir_text, "id": id }))?;
    Ok((
        dir.clone(),
        format!(
            "worktree {dir_text} on {branch} at {}; lane setup ran {} step{}",
            sha7(&head),
            set.steps.len(),
            if set.steps.len() == 1 { "" } else { "s" }
        ),
    ))
}

/// Whether `dir` is a checkout of its own on `branch` (its top level is `dir` itself, its HEAD the branch).
fn is_lane_checkout(ctx: &Ctx, dir: &Path, branch: &str) -> bool {
    let top = git(ctx, dir, &["rev-parse", "--show-toplevel"]);
    let head = git(ctx, dir, &["rev-parse", "--abbrev-ref", "HEAD"]);
    match (top, head) {
        (Ok(t), Ok(h)) => {
            t.success() && h.success() && same_path(Path::new(t.stdout.trim()), dir) && h.stdout.trim() == branch
        }
        _ => false,
    }
}

/// The last non-empty line of a git error.
fn last_line(text: &str) -> String {
    text.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("failed")
        .trim()
        .to_string()
}

/// After `merged`: the lane's worktree, its branch and its scratch dir (`paths.scratch` for the ID, when that
/// path names the ID inside the main checkout) removed. Only the engine's own lane dir is touched
/// ([`checked_lane_dir`]): it is deleted when `git worktree remove --force` removed the worktree and left files
/// behind, or when git refused but the dir is the checkout of `lane/<ID>`; anything else fails the step.
pub fn cleanup(ctx: &Ctx, id: &str) -> Result<String, CasterError> {
    let p = ctx.project()?;
    let root = p.main_root.clone();
    let dir = checked_lane_dir(p, id)?;
    let branch = lane_branch(id);
    let mut removed: Vec<String> = Vec::new();
    let remove_all = |dir: &Path, text: &str| {
        std::fs::remove_dir_all(dir)
            .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot remove {text}: {}", e.kind())))
    };
    if dir.exists() {
        let text = fwd(&dir);
        let gone = git(ctx, &root, &["worktree", "remove", "--force", &text])?;
        if gone.success() {
            if dir.exists() {
                remove_all(&dir, &text)?;
            }
        } else if is_lane_checkout(ctx, &dir, &branch) {
            remove_all(&dir, &text)?;
        } else {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!(
                    "cannot remove {text}: git worktree remove: {}; it is not the checkout of {branch}, so it stays",
                    last_line(&gone.stderr)
                ),
            ));
        }
        removed.push(text);
    }
    git_ok(ctx, &root, &["worktree", "prune"])?;
    let known = git(
        ctx,
        &root,
        &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")],
    )?;
    if known.success() {
        git_ok(ctx, &root, &["branch", "-D", &branch])?;
        removed.push(branch);
    }
    let scratch = p.config.paths.scratch.trim();
    if scratch.contains("{id}") {
        let rel = scratch.replace("{id}", id);
        let inside = Path::new(&rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        let path = root.join(&rel);
        if inside && path != root && path.is_dir() {
            std::fs::remove_dir_all(&path)
                .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot remove {rel}: {}", e.kind())))?;
            removed.push(rel);
        }
    }
    Ok(if removed.is_empty() {
        "nothing left to remove".to_string()
    } else {
        format!("removed {}", removed.join(", "))
    })
}
