//! The lane ops (architecture §8.2, §8.3, §16): `lane plan`, `lane setup`, `lane commit`, `lane report`,
//! `lane show`, `lane list` and `lane clean`, and the lane records of `<ops>/lanes.json`.
//!
//! `lanes.json` is a `caster.lane.list/1` object shared with the hooks: the Agent hook records pending launches
//! keyed by slice ID, SubagentStart records running lanes, and `lane setup --id` completes the record of its own
//! worktree (fact V11's fallback). Every write takes the ops-dir lock and replaces the file atomically.

use crate::brief;
use crate::gate::{self, gate_cfg};
use crate::site::{
    Site, TAIL_LINES, git_raw, git_text, run_sh, sh_env, sh_program, short, slash, status_word, tail, usage,
    verify_command,
};
use caster_contracts::config::{LaneKind, ProjectConfig};
use caster_contracts::flow::{LaneCleanOutput, LaneCommitOutput, LanePlan, LaneSetupOutput, StepTiming};
use caster_contracts::ids::SliceId;
use caster_contracts::input::{
    LaneCleanInput, LaneCommitInput, LaneListInput, LanePlanInput, LaneReportInput, LaneSetupInput, LaneShowInput,
};
use caster_contracts::ledger::{Event, LaneReported, LaneStarted, LedgerLine, Role, Source};
use caster_contracts::report::{LaneReportOutput, LaneShow};
use caster_contracts::state::{LaneInfo, LaneList};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::conventions::CommitKind;
use caster_core::owner::hold_state;
use caster_formats::{report, secrets};
use caster_io::gatelog;
use caster_io::ledger::Filter;
use caster_io::opsfs::{self, OpsLock};
use caster_io::proc::{EnvPolicy, Output};
use caster_io::text::one_line;
use caster_op::{Ctx, same_path};
use caster_templates::{TemplateCtx, sh_quote};
use globset::Glob;
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The lane records file in the ops dir.
pub const LANES_FILE: &str = "lanes.json";

/// The most a lane report input may hold.
const MAX_REPORT: u64 = 1024 * 1024;

/// The lane records, read leniently: a `caster.lane.list/1` object or a bare array; nothing when unreadable.
pub(crate) fn read_lanes(ops: &Path) -> Vec<LaneInfo> {
    let Some(v) = opsfs::read_json::<Value>(&ops.join(LANES_FILE)) else {
        return Vec::new();
    };
    if v.is_array() {
        serde_json::from_value(v).unwrap_or_default()
    } else {
        serde_json::from_value::<LaneList>(v)
            .map(|l| l.lanes)
            .unwrap_or_default()
    }
}

/// Replaces the lane records; the caller holds the ops-dir lock.
fn write_lanes(_lock: &OpsLock, ops: &Path, lanes: Vec<LaneInfo>) -> Result<(), CasterError> {
    let mut list = LaneList::default();
    list.lanes = lanes;
    opsfs::write_json(&ops.join(LANES_FILE), &list)
}

/// Drops the `lanes.json` records of slice `id`'s lanes that are no longer live (reported, cut or stopped), as `lane
/// clean` drops those of the worktrees it removed: after the engine removed a rejected lane to brief its slice again
/// (docs/design/engine.md §3.2), a new lane in the same worktree path is a new record with its own `lane.started`,
/// not the old one's. A live record stays. Returns how many it dropped.
pub fn forget_lanes(ctx: &Ctx, id: &str) -> Result<usize, CasterError> {
    let site = Site::open(ctx)?;
    let lock = site.lock()?;
    let ops = site.ops_dir().to_path_buf();
    let lanes = read_lanes(&ops);
    let before = lanes.len();
    let kept: Vec<LaneInfo> = lanes
        .into_iter()
        .filter(|l| l.id.as_deref() != Some(id) || is_live(l))
        .collect();
    let dropped = before - kept.len();
    if dropped > 0 {
        write_lanes(&lock, &ops, kept)?;
    }
    Ok(dropped)
}

/// The slice ID recorded for the lane in worktree `top`, if any.
pub(crate) fn recorded_id(ops: &Path, top: &Path) -> Option<String> {
    read_lanes(ops)
        .into_iter()
        .rev()
        .find(|l| l.id.is_some() && l.worktree.as_deref().is_some_and(|w| same_path(Path::new(w), top)))
        .and_then(|l| l.id)
}

/// Whether a running or pending lane is live.
pub(crate) fn is_live(l: &LaneInfo) -> bool {
    matches!(l.state.as_str(), "pending" | "running" | "stalled" | "")
}

/// The literal prefix of a path glob: everything before its first glob character.
fn literal_prefix(glob: &str) -> &str {
    let g = glob.trim().trim_start_matches("./");
    match g.find(['*', '?', '[', '{']) {
        Some(i) => &g[..i],
        None => g,
    }
}

/// Whether two path globs may overlap, by their literal prefixes (errs toward yes, architecture §6.6). A token
/// (`@machine/display`, a machine lease, specialists §8) names no path: it overlaps only the same token.
pub(crate) fn globs_overlap(a: &str, b: &str) -> bool {
    match (a.trim().starts_with('@'), b.trim().starts_with('@')) {
        (true, true) => a.trim() == b.trim(),
        (false, false) => {
            let (pa, pb) = (literal_prefix(a), literal_prefix(b));
            pa.starts_with(pb) || pb.starts_with(pa)
        }
        _ => false,
    }
}

/// The `touches` of a slice: its committed brief's, else its plan entry's.
fn touches_of(site: &Site, id: &str) -> Vec<String> {
    if let Ok(Some(b)) = brief::committed(site, id)
        && !b.brief.touches.is_empty()
    {
        return b.brief.touches;
    }
    brief::plan_entry(site, id).map(|p| p.touches).unwrap_or_default()
}

/// `lane plan <ID>`: the exact Agent launch for a slice.
pub(crate) fn plan_op(ctx: &Ctx, input: LanePlanInput) -> Result<LanePlan, CasterError> {
    let site = Site::open(ctx)?;
    let id = site.slice(&input.id)?;
    let Some(b) = brief::committed(&site, &id.raw)? else {
        return Err(CasterError::new(
            ErrorCode::BriefUncommitted,
            format!(
                "the brief of {} is not committed on {}; lanes read only the committed copy",
                id.raw,
                site.branch()
            ),
        )
        .with_run(&format!("caster brief commit {} -m \"<summary>\"", id.raw)));
    };
    let git = site.git_at(site.main_root())?;
    let mut warnings: Vec<String> = Vec::new();
    if let Some(local) = brief::working_copy(&site, &id.raw)
        && local.replace("\r\n", "\n") != b.text.replace("\r\n", "\n")
    {
        warnings.push(format!(
            "W_BRIEF_DIRTY: {} has uncommitted edits in the integration worktree; lanes read the committed copy",
            b.path
        ));
    }
    let findings = brief::lint_brief(&site, &b.brief, Some(&id.raw), &b.text)?;
    if !findings.is_empty() {
        warnings.push(format!(
            "W_BRIEF_LINT: the committed brief has {} lint finding(s); the launch check refuses it: caster brief lint {}",
            findings.len(),
            id.raw
        ));
    }
    let hold = hold_state(&site.owner_acts()?);
    if hold.active {
        warnings.push(format!(
            "W_HOLD: a hold is active{}; the launch check refuses lanes until the owner says go",
            hold.reason.map(|r| format!(" ({r})")).unwrap_or_default()
        ));
    }
    let base = match input.base.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => resolve(&git, s)?,
        None => git.rev_parse(&site.branch_ref())?,
    };
    let mut picks = Vec::new();
    for p in input.picks.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        picks.push(resolve(&git, p)?);
    }
    let mut resume: Option<(PathBuf, Option<String>, String)> = None;
    if let Some(dir) = &input.resume {
        let wanted = if dir.is_absolute() {
            dir.clone()
        } else {
            ctx.cwd.join(dir)
        };
        let wt = git
            .worktrees()?
            .into_iter()
            .find(|w| !w.bare && same_path(&w.path, &wanted))
            .ok_or_else(|| {
                CasterError::new(
                    ErrorCode::NotFound,
                    format!("{} is not a worktree of this repository", slash(&wanted)),
                )
                .with_run("git worktree list")
            })?;
        resume = Some((wt.path.clone(), wt.branch.clone(), wt.head.clone()));
    }

    // Overlap with the live lanes' `touches`.
    let mine = touches_of(&site, &id.raw);
    if !mine.is_empty() {
        let mut seen: Vec<String> = Vec::new();
        for l in read_lanes(site.ops_dir()).iter().filter(|l| is_live(l)) {
            let Some(other) = l.id.as_deref().filter(|o| *o != id.raw) else {
                continue;
            };
            if seen.iter().any(|s| s == other) {
                continue;
            }
            seen.push(other.to_string());
            let theirs = touches_of(&site, other);
            let hits: Vec<String> = mine
                .iter()
                .flat_map(|a| {
                    theirs
                        .iter()
                        .filter(|b| globs_overlap(a, b))
                        .map(move |b| format!("{a} ~ {b}"))
                })
                .collect();
            if !hits.is_empty() {
                warnings.push(format!(
                    "W_OVERLAP: the touches of {} overlap the running lane {other}: {}",
                    id.raw,
                    hits.join(", ")
                ));
            }
        }
    }

    let inline_text = contract(&id, &b.path, &b.commit, &base, &picks, "inline")?;
    let header = inline_text.lines().next().unwrap_or_default().to_string();
    let mut prompt = if input.inline {
        inline_text
    } else {
        format!("{header}\n\nYou are the lane for this slice. Follow your lane contract exactly.\n")
    };
    if let Some((path, branch, head)) = &resume {
        prompt.push_str(&format!(
            "\nResume: your earlier work survives in the worktree {} (branch {}, head {}). Work there: `cd` into it, \
             run `caster lane setup --id {}`, read `git log` and continue from its last commit; do not start over.\n",
            slash(path),
            branch.as_deref().unwrap_or("detached"),
            short(head, 7),
            id.raw
        ));
    }
    // An inline lane is a general-purpose subagent, which the exemption never covers.
    if !input.inline
        && let Some(line) = charter_writes(&site.cfg, &id.raw)
    {
        prompt.push_str(&line);
    }
    let mut out = LanePlan::default();
    out.id = id.raw.clone();
    out.agent = if input.inline {
        "general-purpose".into()
    } else {
        "caster:lane".into()
    };
    out.prompt = prompt;
    out.base = base;
    out.picks = picks;
    out.brief_path = b.path;
    out.brief_commit = b.commit;
    out.inline = input.inline;
    out.resume = resume.map(|(p, _, _)| slash(&p));
    out.warnings = warnings;
    Ok(out)
}

/// The prompt's line for a charter slice (specialists §9.3): the protected globs its engine step may write once the
/// owner opened the charter, and the shapes the hooks lift R-LANE-04 from, so neither a brief nor a lane reads the
/// refusal of another shape as a stop. `None` for every other slice ([`caster_core::config::charter_exempt`]).
/// `lane plan` appends it to a build step's prompt, and the engine to a fix step's: the hooks exempt the lane and
/// the fixer alike.
pub fn charter_writes(cfg: &ProjectConfig, id: &str) -> Option<String> {
    let (_, globs) = caster_core::config::charter_exempt(cfg, id)?;
    let may: Vec<String> = globs
        .iter()
        .filter(|g| !g.starts_with('!'))
        .map(|g| format!("`{g}`"))
        .collect();
    Some(format!(
        "\nCharter writes: an engine step of this charter slice, once the owner opened the charter, may change the \
         protected paths {} (paths not listed stay protected), each with Write/Edit or as the first command of its \
         own Bash call; make a directory in a call of its own. A write of these paths in another shape is refused \
         and needs no owner act: write it again in one of those forms rather than stop. Outside such a step they \
         stay protected.\n",
        may.join(", ")
    ))
}

/// A revision as a full commit SHA; `NOT_FOUND` when it names none.
fn resolve(git: &caster_io::gitx::Git, rev: &str) -> Result<String, CasterError> {
    git.rev_parse(rev).map_err(|_| {
        CasterError::new(
            ErrorCode::NotFound,
            format!("{} does not name a commit", one_line(rev, 60)),
        )
    })
}

/// The lane contract rendered for one slice (`inline` or `workflow` mode), from the single template.
pub(crate) fn contract(
    id: &SliceId,
    brief_path: &str,
    brief_sha: &str,
    base: &str,
    picks: &[String],
    mode: &str,
) -> Result<String, CasterError> {
    let ctx = TemplateCtx::new()
        .with("mode", json!(mode))
        .with("id", json!(id.raw))
        .with("brief_path", json!(brief_path))
        .with("brief_sha", json!(brief_sha))
        .with("base", json!(base))
        .with("picks", json!(picks));
    caster_templates::render("lane/contract.md.j2", &ctx)
}

/// The top level of the lane worktree at `dir` (relative to the context's cwd, or absolute; the cwd when `None`),
/// refused when it is the main checkout.
fn lane_top(site: &Site, ctx: &Ctx, dir: Option<&Path>) -> Result<(caster_io::gitx::Git, PathBuf), CasterError> {
    let dir = match dir {
        Some(d) if d.is_absolute() => d.to_path_buf(),
        Some(d) => ctx.cwd.join(d),
        None => ctx.cwd.clone(),
    };
    let git = site.git_at(&dir)?;
    let top = git.toplevel().to_path_buf();
    if same_path(&top, site.main_root()) {
        return Err(usage(format!(
            "{} is the main checkout; lane setup prepares a lane worktree",
            slash(&top)
        )));
    }
    Ok((git, top))
}

/// One `[lane] setup` command of a lane worktree, as `lane setup` runs it ([`run_sh`]): `sh -c <command>` in the
/// worktree's top level, with the step environment and the gate's timeout. The engine runs these as the items of a
/// job (docs/design/engine.md §3.4) after `lane setup` with `no_steps` recorded the lane, linked and copied.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SetupCommand {
    /// The command, as `[lane] setup` lists it.
    pub command: String,
    /// The shell: `sh` on PATH, or Git for Windows' own (an absolute path).
    pub program: String,
    /// `-c` and the command.
    pub argv: Vec<String>,
    /// The worktree's top level.
    pub cwd: PathBuf,
    /// The variables set over the context's environment: only those whose value is not the context's already.
    pub set: Vec<(String, String)>,
    /// The variables removed from it.
    pub remove: Vec<String>,
    /// At this the command is killed and fails.
    pub timeout: Duration,
}

/// The `[lane] setup` commands of the lane worktree at `dir`, from the main root's trusted config, each as
/// `lane setup` runs it; refused for the main checkout, as `lane setup` refuses it.
pub fn lane_setup_commands(ctx: &Ctx, dir: &Path) -> Result<Vec<SetupCommand>, CasterError> {
    let site = Site::open(ctx)?;
    let (_, top) = lane_top(&site, ctx, Some(dir))?;
    let timeout = gate::timeout_of(&site.cfg);
    let EnvPolicy::Overlay { set, remove } = sh_env(ctx, &top) else {
        return Err(CasterError::new(
            ErrorCode::Internal,
            "a setup command's environment is not an overlay of the context's",
        ));
    };
    // A job's worker runs with the context's environment: what it holds already need not be written down.
    let set: Vec<(String, String)> = set
        .into_iter()
        .filter(|(k, v)| ctx.env.get(k) != Some(v.as_str()))
        .collect();
    Ok(site
        .cfg
        .lane
        .setup
        .iter()
        .map(|cmd| SetupCommand {
            command: cmd.clone(),
            program: sh_program().to_string(),
            argv: vec!["-c".into(), cmd.clone()],
            cwd: top.clone(),
            set: set.clone(),
            remove: remove.clone(),
            timeout,
        })
        .collect())
}

/// `lane setup [DIR] --id ID`: records the lane's slice ID, links and copies the cache dirs from the main root,
/// and runs `lane.setup`, timing each step; with `no_steps` (the engine's launch) it runs none of them.
pub(crate) fn setup_op(ctx: &Ctx, input: LaneSetupInput) -> Result<LaneSetupOutput, CasterError> {
    let site = Site::open(ctx)?;
    let (git, top) = lane_top(&site, ctx, input.dir.as_deref())?;
    let id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(site.slice(raw)?),
        None => None,
    };
    let cfg = site.cfg.clone();
    if id.is_some() && cfg.owner.hold_blocks.iter().any(|r| r == "lane") {
        let hold = hold_state(&site.owner_acts()?);
        if hold.active {
            return Err(CasterError::new(
                ErrorCode::HoldActive,
                format!(
                    "a hold is active{}; lanes wait until the owner says go",
                    hold.reason.map(|r| format!(" ({r})")).unwrap_or_default()
                ),
            )
            .with_run("caster owner state"));
        }
    }
    let mut out = LaneSetupOutput::default();
    out.dir = slash(&top);
    out.id = id.as_ref().map(|i| i.raw.clone());
    if ctx.plan_only() {
        out.linked = cfg.lane.link_dirs.clone();
        out.copied = cfg.lane.copy_dirs.clone();
        out.steps = cfg
            .lane
            .setup
            .iter()
            .map(|s| {
                let mut t = StepTiming::default();
                t.name = s.clone();
                t
            })
            .collect();
        return Ok(out);
    }
    if let Some(id) = &id {
        record_setup(&site, &git, &top, id)?;
    }
    let main = site.main_root().to_path_buf();
    for d in cfg.lane.link_dirs.iter().map(|d| d.trim()).filter(|d| !d.is_empty()) {
        let (src, dst) = (main.join(d), top.join(d));
        if !src.is_dir() {
            out.warnings.push(format!(
                "lane.link_dirs: {d} does not exist in the main checkout; skipped"
            ));
            continue;
        }
        let stats = copy_tree(&src, &dst, true).map_err(|e| io_err(&src, &e))?;
        if stats.copied > 0 {
            out.warnings.push(format!(
                "lane.link_dirs: {} file(s) of {d} could not be hard-linked (another volume?) and were copied",
                stats.copied
            ));
        }
        out.linked.push(d.to_string());
    }
    for d in cfg.lane.copy_dirs.iter().map(|d| d.trim()).filter(|d| !d.is_empty()) {
        let (src, dst) = (main.join(d), top.join(d));
        if !src.is_dir() {
            out.warnings.push(format!(
                "lane.copy_dirs: {d} does not exist in the main checkout; skipped"
            ));
            continue;
        }
        copy_tree(&src, &dst, false).map_err(|e| io_err(&src, &e))?;
        out.copied.push(d.to_string());
    }
    if input.no_steps {
        return Ok(out);
    }
    let timeout = gate::timeout_of(&cfg);
    let total = cfg.lane.setup.len();
    for (i, cmd) in cfg.lane.setup.iter().enumerate() {
        let t0 = Instant::now();
        let o = run_sh(ctx, &top, cmd, timeout)?;
        let mut t = StepTiming::default();
        t.name = cmd.clone();
        t.seconds = (t0.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        t.ok = o.success();
        out.steps.push(t);
        if !o.success() {
            let mut msg = format!(
                "lane setup step {} of {total} failed ({}): {cmd}",
                i + 1,
                status_word(&o)
            );
            let t = tail(&o, TAIL_LINES);
            if !t.is_empty() {
                msg.push('\n');
                msg.push_str(&t);
            }
            return Err(CasterError::new(ErrorCode::GateFailed, msg).with_run("caster lane setup"));
        }
    }
    Ok(out)
}

fn io_err(p: &Path, e: &std::io::Error) -> CasterError {
    CasterError::new(ErrorCode::Io, format!("cannot copy {}: {}", p.display(), e.kind()))
}

/// What [`copy_tree`] did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CopyStats {
    pub linked: u64,
    pub copied: u64,
    pub kept: u64,
}

/// Mirrors the regular files of `src` under `dst`, file by file: hard links when `link` (a copy when the link
/// fails, for example across volumes), else copies (`std::fs::copy` clones the file where the filesystem can).
/// Files that already exist under `dst` are kept; symbolic links are not followed.
pub(crate) fn copy_tree(src: &Path, dst: &Path, link: bool) -> std::io::Result<CopyStats> {
    let mut stats = CopyStats::default();
    let mut stack = vec![(src.to_path_buf(), dst.to_path_buf())];
    while let Some((s, d)) = stack.pop() {
        std::fs::create_dir_all(&d)?;
        for entry in std::fs::read_dir(&s)? {
            let entry = entry?;
            let ft = entry.file_type()?;
            let (sp, dp) = (entry.path(), d.join(entry.file_name()));
            if ft.is_dir() {
                stack.push((sp, dp));
            } else if ft.is_file() {
                if dp.exists() {
                    stats.kept += 1;
                    continue;
                }
                if link && std::fs::hard_link(&sp, &dp).is_ok() {
                    stats.linked += 1;
                    continue;
                }
                std::fs::copy(&sp, &dp)?;
                stats.copied += 1;
            }
        }
    }
    Ok(stats)
}

/// Records the slice ID of the lane in `top`: completes its `lanes.json` record (or a pending launch keyed by the
/// ID), and appends `lane.started` with the ID unless the record already named it.
fn record_setup(site: &Site, git: &caster_io::gitx::Git, top: &Path, id: &SliceId) -> Result<(), CasterError> {
    let branch = git.current_branch()?;
    let head = git.head().unwrap_or_default();
    let kind = branch
        .as_deref()
        .and_then(|b| site.conv.lane_kind(b))
        .unwrap_or(LaneKind::Agent);
    let lock = site.lock()?;
    let ops = site.ops_dir().to_path_buf();
    let mut lanes = read_lanes(&ops);
    let here = lanes
        .iter()
        .rposition(|l| l.worktree.as_deref().is_some_and(|w| same_path(Path::new(w), top)));
    let pending = lanes
        .iter()
        .rposition(|l| l.state == "pending" && l.worktree.is_none() && l.id.as_deref() == Some(id.raw.as_str()));
    let already = here.is_some_and(|i| lanes[i].id.as_deref() == Some(id.raw.as_str()));
    let idx = match (here, pending) {
        (Some(h), Some(p)) => {
            let p_entry = lanes[p].clone();
            let entry = &mut lanes[h];
            if entry.agent_type.is_none() {
                entry.agent_type = p_entry.agent_type;
            }
            if entry.session_id.is_none() {
                entry.session_id = p_entry.session_id;
            }
            lanes.remove(p);
            if p < h { h - 1 } else { h }
        }
        (Some(h), None) => h,
        (None, Some(p)) => p,
        (None, None) => {
            let mut l = LaneInfo::default();
            l.kind = kind;
            l.started = Some(site.ctx.now());
            lanes.push(l);
            lanes.len() - 1
        }
    };
    let entry = &mut lanes[idx];
    entry.id = Some(id.raw.clone());
    entry.worktree = Some(slash(top));
    if entry.branch.is_none() {
        entry.branch = branch.clone();
    }
    if entry.base.is_none() && !head.is_empty() {
        entry.base = Some(head.clone());
    }
    if entry.started.is_none() {
        entry.started = Some(site.ctx.now());
    }
    if matches!(entry.state.as_str(), "" | "pending") {
        entry.state = "running".into();
    }
    let started = entry.clone();
    write_lanes(&lock, &ops, lanes)?;
    if !already {
        let mut ev = LaneStarted::default();
        ev.id = Some(id.raw.clone());
        ev.agent_id = started.agent_id.unwrap_or_default();
        ev.agent_type = started.agent_type.unwrap_or_default();
        ev.worktree = slash(top);
        ev.branch = branch.unwrap_or_default();
        ev.base = started.base.unwrap_or_default();
        site.record_held(&lock, "lane.setup", Event::LaneStarted(ev))?;
    }
    Ok(())
}

/// Whether a branch is one of `git.protected`.
fn is_protected(site: &Site, branch: &str) -> bool {
    site.cfg.git.protected.iter().any(|p| {
        Glob::new(p.trim())
            .map(|g| g.compile_matcher().is_match(branch))
            .unwrap_or(p.trim() == branch)
    })
}

/// `lane commit <ID> -m SUMMARY`: stages every change of the lane worktree and commits it with the lane subject
/// and trailers through the main root's hooks dir (absolute), then confirms a gate pass exists for the new tree.
/// Before the gate it refuses (`EXAM_INVALID`) proof files the merge would refuse whatever the owner allows
/// ([`crate::exam::lane_problems`]): the lane can still fix them, the merge's refusal reaches only the owner.
pub(crate) fn commit_op(ctx: &Ctx, input: LaneCommitInput) -> Result<LaneCommitOutput, CasterError> {
    let site = Site::open(ctx)?;
    let id = site.slice(&input.id)?;
    let summary = input.summary.trim();
    if summary.is_empty() {
        return Err(usage("give the commit summary: -m \"<summary>\""));
    }
    secrets::guard(summary)?;
    let git = site.here()?;
    let top = git.toplevel().to_path_buf();
    let Some(branch) = git.current_branch()? else {
        return Err(usage("HEAD is detached; lane commit commits on the lane's branch"));
    };
    if is_protected(&site, &branch) {
        return Err(CasterError::new(
            ErrorCode::PolicyDenied,
            format!("{branch} is a protected branch (git.protected); lane commit runs in a lane worktree"),
        ));
    }
    let hooks = site.main_root().join(site.cfg.git.hooks_path.trim());
    if !hooks.join("pre-commit").is_file() {
        return Err(CasterError::new(
            ErrorCode::GateMissing,
            format!(
                "no pre-commit hook in {}; the commit would skip the gate",
                slash(&hooks)
            ),
        )
        .with_run("caster gate install"));
    }
    let kind = CommitKind::Lane { id: id.clone() };
    let subject = site.conv.subject_at(&kind, summary, None, ctx.now().date_naive());
    let trailers = site.conv.trailers(&kind);
    let mut out = LaneCommitOutput::default();
    out.id = id.raw.clone();
    out.subject = subject.clone();
    if ctx.plan_only() {
        return Ok(out);
    }
    git_text(ctx, &top, &["add", "--all", "--", "."])?;
    let staged = git_raw(ctx, &top, &["diff", "--cached", "--quiet", "--no-ext-diff"])?;
    if staged.code == Some(0) {
        return Err(usage(format!("nothing to commit in {}", slash(&top))));
    }
    let problems = crate::exam::lane_problems(&site, &top);
    if !problems.is_empty() {
        return Err(CasterError::new(
            ErrorCode::ExamInvalid,
            format!(
                "nothing committed: the merge would refuse these proof files whatever the owner allows, so the lane \
                 fixes them and runs lane commit again: {}",
                one_line(&problems.join("; "), 2000)
            ),
        ));
    }
    let common = git.common_dir()?;
    let g = gate_cfg(&site, &top)?;
    let digest = gatelog::verify_digest(&verify_command(&g.cfg.gate.verify));
    if let Some(hook_digest) = gatelog::hook_digest(&hooks.join("pre-commit"))
        && hook_digest != digest
    {
        return Err(CasterError::new(
            ErrorCode::GateMissing,
            format!(
                "the pre-commit hook in {} was generated for another gate.verify (digest {hook_digest}, the \
                 trusted caster.toml's is {digest}), so the commit's hook would run the old verify itself; \
                 regenerate the hooks in the main checkout",
                slash(&hooks)
            ),
        )
        .with_run("caster gate install"));
    }
    let staged_tree = git.write_tree()?;
    // The gate runs (or resumes, or is waited on) here, before the commit: the hook then finds the pass, and git's
    // timeout never covers a long gate.
    let rerun = format!("caster lane commit {} -m {}", id.raw, sh_quote(summary));
    gate::ensure_pass(ctx, &git, &common, &g, &staged_tree, &rerun)?;
    let sha = match git.commit_or_output(&subject, "", &trailers, &hooks)? {
        Ok(sha) => sha,
        Err(output) => return Err(refused_commit(ctx, &common, &staged_tree, &output, &rerun)),
    };
    out.sha = sha.clone();
    let tree = git_text(ctx, &top, &["rev-parse", &format!("{sha}^{{tree}}")])?
        .trim()
        .to_string();
    out.gate = gatelog::find_pass(&common, &tree, &digest).or_else(|| gate::any_pass(&common, &tree));
    if out.gate.is_none() {
        return Err(CasterError::new(
            ErrorCode::GateMissing,
            format!(
                "committed {} ({subject}), but no gate pass is recorded for its tree; the hooks may be stale",
                short(&sha, 7)
            ),
        )
        .with_run("caster gate run"));
    }
    Ok(out)
}

/// The error of a commit that git refused or that timed out. When the hooks ran (their `caster:` lines are in the
/// output) or git timed out, the commit's output is kept as a run log under the gate dir (URL credentials
/// scrubbed), and a refusal is
/// `GATE_FAILED` naming the hook's step: its own gate, or a chained hook after the pass. Any other refusal is
/// git's own (`GIT_FAILED`, with its first line).
fn refused_commit(ctx: &Ctx, common: &Path, tree: &str, out: &Output, rerun: &str) -> CasterError {
    let all = format!("{}\n{}", out.stdout, out.stderr);
    if !out.timed_out && !all.lines().any(|l| l.trim_start().starts_with("caster: ")) {
        let first = all.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        return CasterError::new(
            ErrorCode::GitFailed,
            format!("git commit failed ({}): {}", status_word(out), one_line(first, 200)),
        );
    }
    let dir = gate::gate_dir(common);
    let log = dir.join(format!("{}.log", gate::new_run_id(ctx.now())));
    let mut text = format!(
        "{} (tree {}, {})\n",
        gate::HOOK_FAIL_MARK,
        short(tree, 7),
        status_word(out)
    );
    text.push_str(&out.stdout);
    text.push_str(&out.stderr);
    // A chained hook may print a remote URL with its credentials: the kept log, like the error's tail, has them
    // scrubbed.
    let text = caster_io::gitx::scrub_urls(&text);
    let kept = std::fs::create_dir_all(&dir).is_ok() && caster_io::fsx::atomic_write(&log, text.as_bytes()).is_ok();
    let where_ = if kept {
        format!("log {}", slash(&log))
    } else {
        "no log could be written".to_string()
    };
    let tail_text = tail(out, TAIL_LINES);
    let mut msg = if out.timed_out {
        format!(
            "git commit timed out after {} s for tree {}, after the gate had passed; the pre-commit hook or a \
             chained hook hung; {where_}",
            crate::site::GIT_TIMEOUT.as_secs(),
            short(tree, 7)
        )
    } else {
        let step = match all.lines().find_map(|l| {
            l.trim()
                .strip_prefix("caster: the ")
                .and_then(|r| r.split_once(" gate failed"))
                .map(|(m, _)| m.to_string())
        }) {
            Some(mode) => format!("the hook's {mode} gate"),
            None if all.contains("caster: the gate already passed") => "a chained pre-commit hook".to_string(),
            None => "the pre-commit hook".to_string(),
        };
        format!(
            "the pre-commit hook refused the commit of tree {} ({}) at {step}; {where_}",
            short(tree, 7),
            status_word(out)
        )
    };
    if !tail_text.is_empty() {
        msg.push('\n');
        msg.push_str(&tail_text);
    }
    let code = if out.timed_out {
        ErrorCode::GitFailed
    } else {
        ErrorCode::GateFailed
    };
    CasterError::new(code, msg).with_run(rerun)
}

/// Reads a report from a file or from stdin, at most [`MAX_REPORT`] bytes.
pub(crate) fn read_input(stdin: bool, file: Option<&Path>, what: &str) -> Result<String, CasterError> {
    let mut buf = Vec::new();
    match (stdin, file) {
        (_, Some(f)) => {
            let fh = std::fs::File::open(f).map_err(|e| {
                CasterError::new(
                    ErrorCode::NotFound,
                    format!("cannot read {}: {}", f.display(), e.kind()),
                )
            })?;
            fh.take(MAX_REPORT + 1)
                .read_to_end(&mut buf)
                .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", f.display(), e.kind())))?;
        }
        (true, None) => {
            std::io::stdin()
                .lock()
                .take(MAX_REPORT + 1)
                .read_to_end(&mut buf)
                .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read stdin: {}", e.kind())))?;
        }
        (false, None) => return Err(usage(format!("give the {what}: --stdin or --file F"))),
    }
    if buf.len() as u64 > MAX_REPORT {
        return Err(usage(format!("the {what} is over {MAX_REPORT} bytes")));
    }
    String::from_utf8(buf).map_err(|_| usage(format!("the {what} is not UTF-8 text")))
}

/// `lane report <ID>`: parses a lane report leniently and records `lane.reported`.
pub(crate) fn report_op(ctx: &Ctx, input: LaneReportInput) -> Result<LaneReportOutput, CasterError> {
    // An engine step's report is its final message, which the engine records in its own process (E3).
    caster_op::refuse_agent_writer(&ctx.env, "lane report")?;
    let site = Site::open(ctx)?;
    let id = site.slice(&input.id)?;
    let text = read_input(input.stdin, input.file.as_deref(), "lane report")?;
    secrets::guard(&text)?;
    let max = usize::try_from(site.cfg.lane.report_max_lines).unwrap_or(usize::MAX);
    let (mut rep, problems) =
        report::parse_lane_report_with_problems(&text, max).map_err(|e| e.into_error(ErrorCode::ReportInvalid))?;
    if !rep.slice.trim().is_empty() && rep.slice.trim() != id.raw {
        return Err(usage(format!(
            "the report is for {}, not {}",
            one_line(rep.slice.trim(), 40),
            id.raw
        )));
    }
    rep.slice = id.raw.clone();
    let mut out = LaneReportOutput::default();
    out.id = id.raw.clone();
    out.problems = problems;
    let ops = site.ops_dir().to_path_buf();
    let agent_of = |lanes: &[LaneInfo]| {
        lanes
            .iter()
            .rev()
            .find(|l| l.id.as_deref() == Some(id.raw.as_str()))
            .and_then(|l| l.agent_id.clone())
    };
    let event = |agent_id: Option<String>| {
        let mut ev = LaneReported::default();
        ev.id = id.raw.clone();
        ev.agent_id = agent_id;
        ev.report = rep.clone();
        ev.report.slice = String::new();
        Event::LaneReported(ev)
    };
    // The report is stored as one ledger line; one over the ledger's line limit is an invalid report, under
    // `--plan` too, not an I/O failure after the fact.
    check_ledger_size(&site, event(agent_of(&read_lanes(&ops))))?;
    if ctx.plan_only() {
        out.report = rep;
        return Ok(out);
    }
    let lock = site.lock()?;
    let mut lanes = read_lanes(&ops);
    let agent_id = agent_of(&lanes);
    let mut touched = false;
    for l in lanes
        .iter_mut()
        .filter(|l| l.id.as_deref() == Some(id.raw.as_str()) && is_live(l))
    {
        l.state = "reported".into();
        touched = true;
    }
    if touched {
        write_lanes(&lock, &ops, lanes)?;
    }
    let ev = event(agent_id);
    check_ledger_size(&site, ev.clone())?;
    site.record_held(&lock, "lane.report", ev)?;
    out.report = rep;
    out.recorded = true;
    Ok(out)
}

/// `REPORT_INVALID` when the `lane.reported` line of `event` would be over the ledger's line limit.
fn check_ledger_size(site: &Site, event: Event) -> Result<(), CasterError> {
    let line = LedgerLine::new(site.ctx.now(), Source::cli("lane.report", Role::Orchestrator), event);
    let bytes = serde_json::to_string(&line).map_or(0, |t| t.len() + 1);
    if bytes > caster_io::ledger::MAX_LINE_BYTES {
        return Err(CasterError::new(
            ErrorCode::ReportInvalid,
            format!(
                "the report takes {bytes} bytes as a ledger line, over the {}-byte limit; shorten its lines \
                 (a report of about 3 KB fits)",
                caster_io::ledger::MAX_LINE_BYTES
            ),
        ));
    }
    Ok(())
}

/// `lane show <ID>`: the last report recorded for a slice.
pub(crate) fn show_op(ctx: &Ctx, input: LaneShowInput) -> Result<LaneShow, CasterError> {
    let site = Site::open(ctx)?;
    let id = site.slice(&input.id)?;
    let mut f = Filter::default();
    f.kinds = vec!["lane.reported".into()];
    f.id = Some(id.raw.clone());
    let lines = site.events(&f)?;
    let Some((ts, r)) = lines.iter().rev().find_map(|l| match &l.event {
        Event::LaneReported(r) if r.id == id.raw => Some((l.ts, r.clone())),
        _ => None,
    }) else {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("no lane report is recorded for {}", id.raw),
        ));
    };
    let mut out = LaneShow::default();
    out.id = id.raw.clone();
    let mut rep = r.report;
    rep.slice = id.raw.clone();
    out.report = Some(rep);
    out.recorded_at = Some(ts);
    out.agent_id = r.agent_id;
    Ok(out)
}

/// `lane list`: the recorded lanes, with each lane worktree that has no record yet.
pub(crate) fn list_op(ctx: &Ctx, _input: LaneListInput) -> Result<LaneList, CasterError> {
    let site = Site::open(ctx)?;
    let mut lanes = read_lanes(site.ops_dir());
    let git = site.git_at(site.main_root())?;
    for w in git.worktrees()? {
        if w.bare || same_path(&w.path, site.main_root()) {
            continue;
        }
        let Some(branch) = w.branch.clone() else {
            continue;
        };
        let Some(kind) = site.conv.lane_kind(&branch) else {
            continue;
        };
        let known = lanes
            .iter()
            .any(|l| l.worktree.as_deref().is_some_and(|p| same_path(Path::new(p), &w.path)));
        if known {
            continue;
        }
        let mut l = LaneInfo::default();
        l.kind = kind;
        l.worktree = Some(slash(&w.path));
        l.branch = Some(branch);
        l.base = Some(w.head.clone());
        l.state = "running".into();
        lanes.push(l);
    }
    let mut out = LaneList::default();
    out.lanes = lanes;
    Ok(out)
}

/// The SHAs the integration branch's merge commits name as their source (`Caster-Source`).
fn merged_sources(site: &Site) -> Result<Vec<String>, CasterError> {
    let out = git_raw(
        site.ctx,
        site.main_root(),
        &[
            "log",
            "-n",
            "5000",
            "--format=%(trailers:key=Caster-Source,valueonly)",
            &site.branch_ref(),
            "--",
        ],
    )?;
    Ok(out
        .stdout
        .lines()
        .map(str::trim)
        .filter(|l| l.len() >= 7 && l.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_string)
        .collect())
}

/// Whether commit `sha` is a lane commit (by its trailers, else its subject).
fn is_lane_commit(site: &Site, sha: &str) -> Result<bool, CasterError> {
    let out = git_text(
        site.ctx,
        site.main_root(),
        &[
            "log",
            "-1",
            "--format=%s%x1f%(trailers:only=true,unfold=true)",
            sha,
            "--",
        ],
    )?;
    let out = out.trim_end();
    let (subject, trailers) = out.split_once('\u{1f}').unwrap_or((out, ""));
    let trailers: Vec<(String, String)> = trailers
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    Ok(matches!(
        site.conv.classify(subject, &trailers),
        CommitKind::Lane { .. }
    ))
}

/// `lane clean --merged`: removes the worktrees of lanes whose work is merged (a merge commit names the head, or
/// an ancestor of it, as its source; or the head is a lane commit on the integration branch). A lane with no
/// commit of its own, or with changes, is kept; branches stay. Then it removes the build caches of merged slices
/// from the main checkout ([`crate::cache`]); `--plan` lists them with their sizes and removes nothing.
pub(crate) fn clean_op(ctx: &Ctx, input: LaneCleanInput) -> Result<LaneCleanOutput, CasterError> {
    if !input.merged {
        return Err(usage("lane clean removes the worktrees of merged lanes: add --merged"));
    }
    let site = Site::open(ctx)?;
    let git = site.git_at(site.main_root())?;
    let branch = site.branch_ref();
    let sources = merged_sources(&site)?;
    let here = site.here().ok().map(|g| g.toplevel().to_path_buf());
    let mut out = LaneCleanOutput::default();
    let mut removed: Vec<PathBuf> = Vec::new();
    for w in git.worktrees()? {
        if w.bare || same_path(&w.path, site.main_root()) || same_path(&w.path, &site.integration) {
            continue;
        }
        let Some(b) = w.branch.as_deref() else {
            continue;
        };
        if site.conv.lane_kind(b).is_none() || w.head.is_empty() {
            continue;
        }
        let path = slash(&w.path);
        // A lane whose head is still an integration commit has no work of its own yet: it is new, not merged.
        let merged = sources
            .iter()
            .any(|s| w.head.starts_with(s.as_str()) || s.starts_with(&w.head))
            || sources.iter().any(|s| git.is_ancestor(&w.head, s).unwrap_or(false))
            || (git.is_ancestor(&w.head, &branch)? && is_lane_commit(&site, &w.head)?);
        if !merged {
            out.kept.push(path);
            continue;
        }
        if here.as_deref().is_some_and(|h| same_path(h, &w.path)) || w.locked {
            out.kept.push(path);
            continue;
        }
        if w.path.is_dir() {
            let dirty = site.git_at(&w.path).and_then(|g| g.dirty()).unwrap_or(1);
            if dirty > 0 {
                out.kept.push(path);
                continue;
            }
        }
        if !ctx.plan_only() {
            let wt = path.clone();
            if git_text(ctx, site.main_root(), &["worktree", "remove", "--", &wt]).is_err() {
                out.kept.push(path);
                continue;
            }
        }
        removed.push(w.path.clone());
        out.removed.push(path);
    }
    if !ctx.plan_only() && !removed.is_empty() {
        let lock = site.lock()?;
        let ops = site.ops_dir().to_path_buf();
        let lanes: Vec<LaneInfo> = read_lanes(&ops)
            .into_iter()
            .filter(|l| {
                !l.worktree
                    .as_deref()
                    .is_some_and(|p| removed.iter().any(|r| slash(r) == p || same_path(Path::new(p), r)))
            })
            .collect();
        write_lanes(&lock, &ops, lanes)?;
    }
    for mut c in crate::cache::merged_caches(&site, &removed)? {
        if !ctx.plan_only()
            && let Err(e) = std::fs::remove_dir_all(&c.path)
        {
            c.reason = Some(format!("cannot remove: {}", e.kind()));
            out.caches_kept.push(c);
            continue;
        }
        out.cache_bytes += c.bytes;
        out.caches.push(c);
    }
    Ok(out)
}
