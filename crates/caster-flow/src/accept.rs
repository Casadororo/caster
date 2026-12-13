//! `accept` (architecture §8.3, R-ACC-01): the acceptance `run:` lines of the brief committed on the integration
//! branch, each one checked with BR009 and with the merger's policy before anything runs.
//!
//! The brief is read with `git show <brief_commit>:<path>`, and the commit must be on the integration branch, so an
//! edited copy in a lane worktree is never what runs. Every line is checked first; one refused line fails the
//! whole acceptance with `POLICY_DENIED` and nothing runs. The lines then run with `sh -c` in the target
//! directory, each with the timeout `gate.timeout_min` of the config committed at the integration head, and every
//! line runs even after one fails, so the result shows all of them. The ledger gets `acceptance.run`, best effort.

use crate::brief;
use crate::gate::timeout_of;
use crate::site::{Site, TAIL_LINES, run_sh, short, slash, status_word, tail, usage};
use caster_contracts::flow::{AcceptanceKind, AcceptanceResult, AcceptanceRun};
use caster_contracts::ids::SliceId;
use caster_contracts::input::AcceptInput;
use caster_contracts::ledger::{AcceptanceRunEvent, Event};
use caster_contracts::{CasterError, ErrorCode};
use caster_formats::brief::run_line_violation;
use caster_io::text::one_line;
use caster_op::Ctx;
use caster_policy::{Actor, BashContext, ScriptFile, Shell, Verdict, check_bash_with};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// What is at the path of a script file an acceptance line runs, for `BashContext::read_script_file` (R-OWN-01,
/// app.md §4.1): a relative path resolves against the line's directory. `None` when there is no regular file there
/// (missing, a directory, a device name). A network path is never opened, and a file that exists but cannot be
/// opened or read is [`ScriptFile::Unreadable`], which R-OWN-01 refuses. Of a regular file at most
/// `SCRIPT_MAX_BYTES + 1` bytes are read, and `caster_policy::script_file` passes them as text only when they are
/// UTF-8 within the cap. The open handle is checked again, so a path that stopped being a regular file after the
/// first look is not read (on Windows no regular path can turn into a pipe; on Unix a swap to a FIFO between the
/// two looks could still hold the open).
///
/// Kept in step with its twin `caster_hooks::util::read_script` (crates/caster-hooks/src/util.rs): the hook and the
/// merge's acceptance must answer alike for the same script. Their shared home would be caster-io, outside
/// this slice; change both together.
fn read_script(dir: &Path, path: &Path) -> Option<ScriptFile> {
    use caster_policy::{SCRIPT_MAX_BYTES, ScriptPath};
    use std::io::Read;
    let path = dir.join(path);
    match caster_policy::script_path(&path) {
        ScriptPath::Local => {}
        ScriptPath::Remote => return Some(ScriptFile::Unreadable { head: String::new() }),
        _ => return None,
    }
    // A FIFO or a device would block the open or the read: only a regular file is opened.
    if !std::fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    let unreadable = || Some(ScriptFile::Unreadable { head: String::new() });
    let Ok(file) = std::fs::File::open(&path) else {
        return unreadable();
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return None;
    }
    let mut bytes = Vec::new();
    if file.take(SCRIPT_MAX_BYTES + 1).read_to_end(&mut bytes).is_err() {
        return unreadable();
    }
    Some(caster_policy::script_file(&bytes))
}

/// Why one acceptance line may not run: BR009, or the merger's policy for a command started in `dir`, on
/// `branch` when the worktree has one checked out. `None` when it may.
fn refusal(spec: &caster_policy::PolicySpec, line: &str, dir: &Path, branch: Option<&str>) -> Option<String> {
    if let Some(why) = run_line_violation(line) {
        return Some(format!("BR009: the line {why}"));
    }
    policy_refusal(spec, line, dir, branch)
}

/// Why the merger's policy `spec` refuses one acceptance line started in `dir` (`<rule>: <reason>`), `None` when it
/// allows it. `brief lint` asks the same of each `run:` line (BR009), so a line the merge would refuse, one the
/// parser cannot read included, is sent back to the brief writer instead of reaching the owner at merge.
pub(crate) fn policy_refusal(
    spec: &caster_policy::PolicySpec,
    line: &str,
    dir: &Path,
    branch: Option<&str>,
) -> Option<String> {
    let mut bc = BashContext::default();
    bc.cwd = Some(dir);
    bc.branch = branch;
    let read = |p: &Path| read_script(dir, p);
    bc.read_script_file = Some(&read);
    match check_bash_with(spec, line, Shell::Sh, false, &bc) {
        Verdict::Allow => None,
        Verdict::Deny { rule, reason, .. } | Verdict::Ask { rule, reason } => Some(format!("{rule}: {reason}")),
        _ => Some("the merger's policy does not allow it".into()),
    }
}

/// The acceptance of [`crate::accept`]; with `run` false (plan mode) the lines are checked but not run.
pub(crate) fn accept_impl(
    ctx: &Ctx,
    id: &SliceId,
    dir: &Path,
    brief_commit: &str,
    run: bool,
) -> Result<AcceptanceResult, CasterError> {
    let site = Site::open(ctx)?;
    let commit = brief_commit.trim();
    if commit.is_empty() || commit.starts_with('-') || commit.contains(['\n', '\0', ' ']) {
        return Err(usage(format!("{:?} is not a brief commit", one_line(commit, 60))));
    }
    if !dir.is_dir() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("no directory {}", slash(dir)),
        ));
    }
    let git = site.git_at(site.main_root())?;
    let full = git.rev_parse(commit).map_err(|_| {
        CasterError::new(
            ErrorCode::BriefUncommitted,
            format!("{} does not name a commit", one_line(commit, 60)),
        )
    })?;
    if !git.is_ancestor(&full, &site.branch_ref())? {
        return Err(CasterError::new(
            ErrorCode::BriefUncommitted,
            format!(
                "{} is not on {}; acceptance runs only a brief committed there",
                short(&full, 7),
                site.branch()
            ),
        ));
    }
    let b = brief::at_commit(&site, &id.raw, &full)?;
    if !b.brief.id.is_empty() && b.brief.id != id.raw {
        return Err(CasterError::new(
            ErrorCode::BriefLint,
            format!(
                "{} at {} is the brief of {}, not {}",
                b.path,
                short(&full, 7),
                b.brief.id,
                id.raw
            ),
        ));
    }
    let (cfg, _) = site.committed_cfg()?;
    let timeout = timeout_of(&cfg);
    let lines: Vec<_> = b
        .brief
        .acceptance
        .iter()
        .filter(|c| c.kind == AcceptanceKind::Run)
        .cloned()
        .collect();
    let mut out = AcceptanceResult::default();
    out.id = id.raw.clone();
    out.brief_commit = full.clone();
    out.dir = slash(dir);

    let spec = ctx.providers.policy.spec(ctx, Actor::Merger, Some(dir));
    let branch = site.git_at(dir).ok().and_then(|g| g.current_branch().ok().flatten());
    let mut refused: Vec<String> = Vec::new();
    for c in &lines {
        let mut r = AcceptanceRun::default();
        r.check = c.clone();
        if let Some(why) = refusal(&spec, &c.text, dir, branch.as_deref()) {
            refused.push(format!("line {} ({why}): {}", c.line, one_line(&c.text, 120)));
            r.denied = Some(why);
        }
        out.runs.push(r);
    }
    if !refused.is_empty() {
        if run {
            record(&site, &out, false, out.runs.iter().filter(|r| r.denied.is_some()));
        }
        return Err(CasterError::new(
            ErrorCode::PolicyDenied,
            format!(
                "the acceptance of {} is refused before anything ran: {}",
                id.raw,
                refused.join("; ")
            ),
        ));
    }
    if !run {
        out.ok = !lines.is_empty();
        return Ok(out);
    }
    for r in &mut out.runs {
        let t0 = Instant::now();
        let o = run_sh(ctx, dir, &r.check.text, timeout)?;
        r.seconds = (t0.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        r.exit = o.code;
        r.ok = o.success();
        r.tail = if r.ok {
            String::new()
        } else {
            let t = tail(&o, TAIL_LINES);
            if t.is_empty() {
                status_word(&o)
            } else {
                format!("{}\n{t}", status_word(&o))
            }
        };
    }
    out.ok = !out.runs.is_empty() && out.runs.iter().all(|r| r.ok);
    let ok = out.ok;
    record(&site, &out, ok, out.runs.iter().filter(|r| !r.ok));
    Ok(out)
}

/// `acceptance.run` in the ledger; best effort (module docs).
fn record<'a>(site: &Site, out: &AcceptanceResult, ok: bool, failed: impl Iterator<Item = &'a AcceptanceRun>) {
    let mut ev = AcceptanceRunEvent::default();
    ev.id = out.id.clone();
    ev.brief_commit = out.brief_commit.clone();
    ev.ok = ok;
    ev.failed = failed.map(|r| one_line(&r.check.text, 200)).collect();
    let _ = site.record("accept", Event::AcceptanceRun(ev));
}

/// `accept <ID> [--on DIR]`: the committed brief's acceptance lines in this worktree (or `DIR`).
pub(crate) fn accept_op(ctx: &Ctx, input: AcceptInput) -> Result<AcceptanceResult, CasterError> {
    let site = Site::open(ctx)?;
    let id = site.slice(&input.id)?;
    let dir: PathBuf = match &input.on {
        Some(d) if d.is_absolute() => d.clone(),
        Some(d) => ctx.cwd.join(d),
        None => site.here()?.toplevel().to_path_buf(),
    };
    let Some(commit) = site.brief_commit(&id.raw)? else {
        return Err(CasterError::new(
            ErrorCode::BriefUncommitted,
            format!("the brief of {} is not committed on {}", id.raw, site.branch()),
        )
        .with_run(&format!("caster brief commit {} -m \"<summary>\"", id.raw)));
    };
    let out = accept_impl(ctx, &id, &dir, &commit, !ctx.plan_only())?;
    if ctx.plan_only() || out.ok {
        return Ok(out);
    }
    if out.runs.is_empty() {
        return Err(CasterError::new(
            ErrorCode::AcceptanceFailed,
            format!("the brief of {} has no `run:` line to accept", id.raw),
        ));
    }
    let failed: Vec<String> = out
        .runs
        .iter()
        .filter(|r| !r.ok)
        .map(|r| {
            let first = r.tail.lines().next().unwrap_or("failed");
            format!("line {} ({first}): {}", r.check.line, one_line(&r.check.text, 120))
        })
        .collect();
    Err(CasterError::new(
        ErrorCode::AcceptanceFailed,
        format!(
            "{} of {} acceptance line(s) of {} failed: {}",
            failed.len(),
            out.runs.len(),
            id.raw,
            failed.join("; ")
        ),
    ))
}
