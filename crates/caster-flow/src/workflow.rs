//! `workflow render lanes|review-fix` (architecture §8.3, R-WF-02): Claude Code Workflow scripts for a chain of
//! slices, rendered from `templates/workflows/`.
//!
//! Every script starts with the preamble step (the hold and brief-lint checks the launch hooks may not see for
//! workflow-internal agents, fact V13) and contains no commit, push or SendMessage step; only foreground commands
//! run. The lane steps carry the lane contract rendered from the same template as the lane agent.

use crate::brief;
use crate::lane::read_lanes;
use crate::site::{Site, slash, usage};
use caster_contracts::flow::{ReviewPacket, WorkflowKind, WorkflowRender};
use caster_contracts::ids::SliceId;
use caster_contracts::input::WorkflowRenderInput;
use caster_contracts::review::{DecisionValue, Review};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::conventions::CommitKind;
use caster_io::fsx::atomic_write;
use caster_io::opsfs;
use caster_op::{Ctx, same_path};
use caster_templates::{TemplateCtx, VERSION};
use serde_json::{Value, json};

/// Steps a rendered workflow never contains (R-WF-02): commits, pushes, messages to agents, background commands.
pub const FORBIDDEN_STEPS: &[&str] = &[
    "git commit",
    "git push",
    "caster push",
    "merge finish",
    "SendMessage",
    "sendMessage",
    "run_in_background",
    "--no-verify",
];

/// The forbidden steps a script contains.
pub fn forbidden_steps(script: &str) -> Vec<&'static str> {
    FORBIDDEN_STEPS.iter().copied().filter(|s| script.contains(s)).collect()
}

/// `workflow render`.
pub(crate) fn render_op(ctx: &Ctx, input: WorkflowRenderInput) -> Result<WorkflowRender, CasterError> {
    let site = Site::open(ctx)?;
    let mut ids: Vec<SliceId> = Vec::new();
    for raw in input.ids.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let id = site.slice(raw)?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err(usage("give the slices: --ids ID..."));
    }
    let script = match input.kind {
        WorkflowKind::ReviewFix => render_review_fix(&site, &ids)?,
        _ => render_lanes(&site, &ids)?,
    };
    let mut out = WorkflowRender::default();
    out.kind = input.kind;
    out.ids = ids.iter().map(|i| i.raw.clone()).collect();
    if let Some(f) = &input.out {
        let path = if f.is_absolute() { f.clone() } else { ctx.cwd.join(f) };
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| {
                CasterError::new(
                    ErrorCode::Io,
                    format!("cannot create {}: {}", parent.display(), e.kind()),
                )
            })?;
        }
        atomic_write(&path, script.as_bytes())?;
        out.out = Some(slash(&path));
    }
    out.script = script;
    Ok(out)
}

/// The lanes script: one lane per slice, each from its committed brief, based on the integration head.
fn render_lanes(site: &Site, ids: &[SliceId]) -> Result<String, CasterError> {
    let git = site.git_at(site.main_root())?;
    let base = git.rev_parse(&site.branch_ref())?;
    let mut slices: Vec<Value> = Vec::new();
    for id in ids {
        let Some(b) = brief::committed(site, &id.raw)? else {
            return Err(CasterError::new(
                ErrorCode::BriefUncommitted,
                format!("the brief of {} is not committed on {}", id.raw, site.branch()),
            )
            .with_run(&format!("caster brief commit {} -m \"<summary>\"", id.raw)));
        };
        slices.push(json!({
            "id": id.raw,
            "brief_path": b.path,
            "brief_sha": b.commit,
            "base": base,
            "picks": Vec::<String>::new(),
        }));
    }
    let lane = &site.cfg.roles.lane;
    let mut tctx = TemplateCtx::new()
        .with("version", json!(VERSION))
        .with("slices", Value::Array(slices));
    if !lane.model.trim().is_empty() {
        tctx.insert("model", json!(lane.model.trim()));
    }
    if let Some(e) = lane.effort.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        tctx.insert("effort", json!(e));
    }
    caster_templates::render("workflows/lanes.js.j2", &tctx)
}

/// The review-fix script: per slice, the recorded review packet (no review when there is none), the lane's
/// worktree and the findings decided `fix`.
fn render_review_fix(site: &Site, ids: &[SliceId]) -> Result<String, CasterError> {
    let reviews = site.ops_dir().join("reviews");
    let mut slices: Vec<Value> = Vec::new();
    for id in ids {
        let key = site.grammar().review_key(id);
        let packet = opsfs::read_json::<ReviewPacket>(&reviews.join(format!("{key}.packet.json")))
            .map(|p| p.prompt)
            .unwrap_or_default();
        let fixes: Vec<String> = opsfs::read_json::<Review>(&reviews.join(format!("{key}.json")))
            .map(|r| {
                r.findings
                    .iter()
                    .filter(|f| f.decision.as_ref().is_some_and(|d| d.value == DecisionValue::Fix))
                    .map(|f| {
                        let at = match f.line {
                            Some(l) => format!("{}:{l}", f.file),
                            None => f.file.clone(),
                        };
                        format!("{at} — {}. Fix: {}", f.summary.trim(), f.fix.trim())
                    })
                    .collect()
            })
            .unwrap_or_default();
        if packet.is_empty() && fixes.is_empty() {
            return Err(CasterError::new(
                ErrorCode::ReviewMissing,
                format!("{} has no review packet and no decided fix", id.raw),
            )
            .with_run(&format!("caster review packet {}", id.raw)));
        }
        let worktree = lane_worktree(site, id).map(|p| slash(&p)).unwrap_or_default();
        if !fixes.is_empty() && worktree.is_empty() {
            return Err(CasterError::new(
                ErrorCode::NotFound,
                format!("{} has decided fixes but no lane worktree to apply them in", id.raw),
            )
            .with_run("caster lane list"));
        }
        slices.push(json!({"id": id.raw, "packet": packet, "worktree": worktree, "fixes": fixes}));
    }
    let tctx = TemplateCtx::new()
        .with("version", json!(VERSION))
        .with("slices", Value::Array(slices));
    caster_templates::render("workflows/review_fix.js.j2", &tctx)
}

/// The worktree of a slice's lane: the recorded one, else a lane worktree whose branch holds a lane commit of the
/// slice.
fn lane_worktree(site: &Site, id: &SliceId) -> Option<std::path::PathBuf> {
    let recorded = read_lanes(site.ops_dir())
        .into_iter()
        .rev()
        .filter(|l| l.id.as_deref() == Some(id.raw.as_str()))
        .filter_map(|l| l.worktree)
        .map(std::path::PathBuf::from)
        .find(|p| p.is_dir());
    if recorded.is_some() {
        return recorded;
    }
    let git = site.git_at(site.main_root()).ok()?;
    let branch = site.branch_ref();
    for w in git.worktrees().ok()? {
        if w.bare || same_path(&w.path, site.main_root()) || !w.path.is_dir() {
            continue;
        }
        let Some(b) = w.branch.as_deref() else {
            continue;
        };
        if site.conv.lane_kind(b).is_none() {
            continue;
        }
        let range = format!("{branch}..refs/heads/{b}");
        let Ok(commits) = git.log(&range, None, None) else {
            continue;
        };
        let mine = commits.iter().any(|c| {
            matches!(site.conv.classify(&c.subject, &c.trailers), CommitKind::Lane { id: ref l } if l.raw == id.raw)
        });
        if mine {
            return Some(w.path);
        }
    }
    None
}
