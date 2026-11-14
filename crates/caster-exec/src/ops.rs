//! The ops of this crate (architecture §8.2): executor and run.
//!
//! Each op's consts, `Input` and `Output` are frozen by the bootstrap (build plan §1.2).

use crate::paths::{guard_path, kind_of, machine_entry, policy_path, resolve, runs_dir};
use crate::{InstallOpts, RunRequest};
use caster_contracts::exec::{
    ExecutorClone, ExecutorFetch, ExecutorInfo, ExecutorInstall, ExecutorList, ExecutorRuns, RunLock, RunSummary,
    SmokeResult,
};
use caster_contracts::input::{
    ExecutorCloneInput, ExecutorFetchInput, ExecutorInstallInput, ExecutorListInput, ExecutorRunsInput,
    ExecutorSmokeInput, RunInput,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, Effect, Family, McpFamily, McpMeta, Op, Registry, RenderOpts, RenderText, expand_home};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

caster_op::declare_output!(
    /// An op output of this crate: it serialises as, and has the JSON Schema of, its data contract.
    pub Out
);

/// `caster executor list` (reads): list the configured executors.
pub struct ExecutorListOp;

impl Op for ExecutorListOp {
    const NAME: &'static str = "executor.list";
    const CLI: &'static [&'static str] = &["executor", "list"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "List the configured executors";
    const DATA_CONTRACT: &'static str = "caster.executor.list/1";
    type Input = ExecutorListInput;
    type Output = Out<ExecutorList>;

    fn run(ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
        Ok(list(ctx).into())
    }
}

/// `caster executor runs` (reads): list executor runs.
pub struct ExecutorRunsOp;

impl Op for ExecutorRunsOp {
    const NAME: &'static str = "executor.runs";
    const CLI: &'static [&'static str] = &["executor", "runs"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "List executor runs";
    const DATA_CONTRACT: &'static str = "caster.executor.runs/1";
    const MCP: Option<McpMeta> = Some(McpMeta::new("runs", McpFamily::Admin, McpMeta::ORCHESTRATOR_ROLES));
    type Input = ExecutorRunsInput;
    type Output = Out<ExecutorRuns>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        runs(ctx, &input).map(Into::into)
    }
}

/// `caster executor clone` (writes the machine): create or refresh an executor's sandboxed clone.
pub struct ExecutorCloneOp;

impl Op for ExecutorCloneOp {
    const NAME: &'static str = "executor.clone";
    const CLI: &'static [&'static str] = &["executor", "clone"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Machine;
    const ABOUT: &'static str = "Create or refresh an executor's sandboxed clone";
    const DATA_CONTRACT: &'static str = "caster.executor.clone/1";
    type Input = ExecutorCloneInput;
    type Output = Out<ExecutorClone>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let r = resolve(ctx, &input.name)?;
        let id = input.id.as_deref().map(|raw| parse_id(ctx, raw)).transpose()?;
        let cfg = crate::paths::project_config(ctx);
        let mut out = ExecutorClone::default();
        out.name = r.env.name.clone();
        out.clone = r.env.clone.to_string_lossy().into_owned();
        out.sparse = crate::sparse_patterns(&cfg, &r.env.project.hide);
        out.branch = id.as_ref().map(|id| crate::paths::branch(&r.env.name, &id.raw));
        if ctx.plan_only() {
            return Ok(out.into());
        }
        crate::clone_for(ctx, &r.env)?;
        if let Some(id) = &id {
            out.branch = Some(crate::prepare_branch(ctx, &r.env, id)?);
        }
        out.leaks = crate::tree_leaks(ctx, &r.env)?;
        Ok(out.into())
    }
}

/// `caster executor install` (writes the machine): install the guard and the config block in an executor's home.
pub struct ExecutorInstallOp;

impl Op for ExecutorInstallOp {
    const NAME: &'static str = "executor.install";
    const CLI: &'static [&'static str] = &["executor", "install"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Machine;
    const ABOUT: &'static str = "Install the guard and the config block in an executor's home";
    const DATA_CONTRACT: &'static str = "caster.executor.install/1";
    type Input = ExecutorInstallInput;
    type Output = Out<ExecutorInstall>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let r = resolve(ctx, &input.name)?;
        crate::install(ctx, &r, &InstallOpts::default()).map(Into::into)
    }
}

/// `caster executor smoke` (reads): check an executor's login and its guard.
pub struct ExecutorSmokeOp;

impl Op for ExecutorSmokeOp {
    const NAME: &'static str = "executor.smoke";
    const CLI: &'static [&'static str] = &["executor", "smoke"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Read;
    const ABOUT: &'static str = "Check an executor's login and its guard";
    const DATA_CONTRACT: &'static str = "caster.executor.smoke/1";
    type Input = ExecutorSmokeInput;
    type Output = Out<SmokeResult>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let r = resolve(ctx, &input.name)?;
        crate::smoke(ctx, &r).map(Into::into)
    }
}

/// `caster executor fetch` (writes the repository): fetch an executor's branch into the primary.
pub struct ExecutorFetchOp;

impl Op for ExecutorFetchOp {
    const NAME: &'static str = "executor.fetch";
    const CLI: &'static [&'static str] = &["executor", "fetch"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Repo;
    const ABOUT: &'static str = "Fetch an executor's branch into the primary";
    const DATA_CONTRACT: &'static str = "caster.executor.fetch/1";
    type Input = ExecutorFetchInput;
    type Output = Out<ExecutorFetch>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let r = resolve(ctx, &input.name)?;
        let id = parse_id(ctx, &input.id)?;
        if ctx.plan_only() {
            return Ok(crate::run::fetch_output(&r.env.name, &id.raw, String::new()).into());
        }
        let sha = crate::fetch_back(ctx, &r.env, &id)?;
        Ok(crate::run::fetch_output(&r.env.name, &id.raw, sha).into())
    }
}

/// `caster run` (writes the ops dir): run a slice on an executor, in the foreground.
pub struct RunOp;

impl Op for RunOp {
    const NAME: &'static str = "run";
    const CLI: &'static [&'static str] = &["run"];
    const FAMILY: Family = Family::Exec;
    const EFFECT: Effect = Effect::Ops;
    const ABOUT: &'static str = "Run a slice on an executor, in the foreground";
    const DATA_CONTRACT: &'static str = "caster.run/1";
    type Input = RunInput;
    type Output = Out<RunSummary>;

    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError> {
        let id = parse_id(ctx, &input.id)?;
        let name = match input.executor.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => n.to_string(),
            None => crate::run::brief_executor(ctx, &id.raw).ok_or_else(|| {
                CasterError::new(
                    ErrorCode::Usage,
                    format!("name the executor of {0}: caster run {0} --executor N", id.raw),
                )
            })?,
        };
        let r = resolve(ctx, &name)?;
        let req = RunRequest {
            env: r.env,
            id,
            timeout: input
                .timeout
                .filter(|m| *m > 0)
                .map_or(crate::DEFAULT_TIMEOUT, |m| Duration::from_secs(u64::from(m) * 60)),
            ..RunRequest::default()
        };
        if ctx.plan_only() {
            let mut s = RunSummary::default();
            s.executor = req.env.name.clone();
            s.id = req.id.raw.clone();
            s.started_at = ctx.now();
            return Ok(s.into());
        }
        crate::run(ctx, &req).map(Into::into)
    }
}

// Text renderings: compact, one line per item.

impl RenderText for Out<ExecutorList> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.executors.is_empty() {
            out.push_str(
                "no executors: allow one in caster.toml ([executors.<name>]) and configure it on this machine\n",
            );
            return;
        }
        for e in &self.executors {
            let mut state: Vec<&str> = vec![if e.enabled { "allowed" } else { "not allowed" }];
            state.push(if e.configured {
                "configured"
            } else {
                "not configured here"
            });
            if e.configured {
                state.push(if e.installed { "installed" } else { "not installed" });
            }
            let _ = write!(out, "{} ({}): {}", e.name, e.kind, state.join(", "));
            if let Some(id) = &e.running {
                let _ = write!(out, "; running {id}");
            }
            out.push('\n');
        }
    }
}

impl RenderText for Out<ExecutorRuns> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.runs.is_empty() {
            out.push_str("no executor runs\n");
            return;
        }
        for r in &self.runs {
            out.push_str(&run_line(r));
            out.push('\n');
        }
        if let Some(c) = &self.next_cursor {
            let _ = writeln!(out, "more: --cursor {c}");
        }
    }
}

/// One run as a line: executor, ID, start, outcome, calls and the hand-off's verdict.
fn run_line(r: &RunSummary) -> String {
    let outcome = if r.timed_out {
        "timed out".to_string()
    } else {
        match r.exit {
            Some(c) => format!("exit {c}"),
            None if r.ended_at.is_none() => "no end recorded".to_string(),
            None => "killed".to_string(),
        }
    };
    let mut line = format!(
        "{} {} {} {}, {} events, {} tool calls",
        r.executor,
        r.id,
        r.started_at.format("%Y-%m-%d %H:%M"),
        outcome,
        r.events,
        r.tool_calls
    );
    if let Some(h) = &r.handoff {
        if !h.accepted.is_empty() {
            let _ = write!(line, ", accepted {}", h.accepted);
        }
        if !h.sha.is_empty() {
            let _ = write!(line, " at {}", short(&h.sha, 7));
        }
    }
    if let Some(head) = &r.branch_head {
        let _ = write!(line, "; branch head {}", short(head, 7));
    }
    line
}

/// The first `n` characters of a string (the whole string when shorter).
fn short(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

impl RenderText for Out<ExecutorClone> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let _ = writeln!(out, "{}: clone {}", self.name, self.clone);
        if let Some(b) = &self.branch {
            let _ = writeln!(out, "branch {b}");
        }
        let _ = writeln!(out, "sparse checkout: {}", self.sparse.join(" "));
        if self.leaks.is_empty() {
            out.push_str("the visible tree passes the leak lint\n");
        } else {
            let _ = writeln!(
                out,
                "LEAKS in the visible tree ({}); runs are refused until they are gone:",
                self.leaks.len()
            );
            for f in &self.leaks {
                match f.line {
                    Some(n) => {
                        let _ = writeln!(out, "  {} (line {n})", f.message);
                    }
                    None => {
                        let _ = writeln!(out, "  {}", f.message);
                    }
                }
            }
        }
    }
}

impl RenderText for Out<ExecutorInstall> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let verb = if self.result.is_some() {
            "installed"
        } else {
            "would install"
        };
        let _ = writeln!(out, "{}: {verb} ({} steps)", self.name, self.plan.steps.len());
        for s in &self.plan.steps {
            let _ = writeln!(out, "  {:?} {}", s.action, s.path);
        }
        if self.shim.is_empty() {
            out.push_str("PATH shim: no tools\n");
        } else {
            let _ = writeln!(out, "PATH shim: {}", self.shim.join(", "));
        }
        for n in &self.notes {
            let _ = writeln!(out, "note: {n}");
        }
    }
}

impl RenderText for Out<SmokeResult> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        let yes = |b: bool| if b { "yes" } else { "no" };
        let _ = writeln!(
            out,
            "{}: logged in {}, guard blocks a write outside the clone {}",
            self.name,
            yes(self.logged_in),
            yes(self.guard_blocks)
        );
        for f in &self.findings {
            let _ = writeln!(out, "  {f}");
        }
    }
}

impl RenderText for Out<ExecutorFetch> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        if self.sha.is_empty() {
            let _ = writeln!(out, "would fetch {}/{} into {}", self.name, self.id, self.git_ref);
        } else {
            let _ = writeln!(out, "{} {}", self.git_ref, short(&self.sha, 12));
        }
    }
}

impl RenderText for Out<RunSummary> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        out.push_str(&run_line(&self.0));
        out.push('\n');
        let last = caster_io::text::one_line(&self.last_message, 300);
        if !last.is_empty() {
            let _ = writeln!(out, "last: {last}");
        }
    }
}

/// A slice ID of the project's grammar, or `USAGE`.
fn parse_id(ctx: &Ctx, raw: &str) -> Result<caster_contracts::ids::SliceId, CasterError> {
    let p = ctx.project()?;
    let g = caster_core::ids::IdGrammar::from_cfg(&p.config.ids)?;
    g.parse(raw.trim()).ok_or_else(|| {
        CasterError::new(
            ErrorCode::Usage,
            format!("{} is not a slice ID of this project", raw.trim()),
        )
    })
}

/// `executor list`: every executor the project allows or this machine configures for it.
fn list(ctx: &Ctx) -> ExecutorList {
    let mut names: Vec<String> = Vec::new();
    if let Some(p) = &ctx.project {
        names.extend(p.config.executors.keys().cloned());
    }
    let id = ctx.project.as_ref().map(|p| p.id.as_str());
    for e in &ctx.user.executors {
        let for_us = e.project.is_empty() || Some(e.project.as_str()) == id;
        if !e.name.is_empty() && for_us && !names.contains(&e.name) {
            names.push(e.name.clone());
        }
    }
    let home = ctx.env.home();
    let mut out = ExecutorList::default();
    for name in names {
        let mut info = ExecutorInfo::default();
        info.name = name.clone();
        info.kind = kind_of(ctx, &name);
        info.enabled = ctx
            .project
            .as_ref()
            .and_then(|p| p.config.executors.get(&name))
            .is_some_and(|x| x.enabled);
        if let Some(e) = machine_entry(ctx, &name) {
            info.configured = true;
            info.clone = (!e.clone.trim().is_empty()).then(|| e.clone.trim().to_string());
            info.home = (!e.home.trim().is_empty()).then(|| e.home.trim().to_string());
            if let Some(h) = expand_home(e.home.trim(), home.as_deref()) {
                info.installed = guard_path(&h).is_file() && policy_path(&h).is_file();
            }
        }
        if let Some(p) = &ctx.project {
            info.running = running(&runs_dir(&p.ops_dir, &name), &crate::paths::host(ctx));
        }
        out.executors.push(info);
    }
    out
}

/// The ID of a run whose lock may still be held: a live process on this machine, or a holder on another.
fn running(dir: &Path, this_host: &str) -> Option<String> {
    let rd = std::fs::read_dir(dir).ok()?;
    rd.flatten().find_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        let id = name.strip_suffix(".lock")?;
        let lock: RunLock = caster_io::opsfs::read_json(&e.path())?;
        crate::run::lock_live(&lock, this_host).then(|| id.to_string())
    })
}

/// `executor runs [N]`: the summaries, newest first, paged by `--limit` (default 20) and `--cursor`.
fn runs(ctx: &Ctx, input: &ExecutorRunsInput) -> Result<ExecutorRuns, CasterError> {
    let p = ctx.project()?;
    let root = p.ops_dir.join("runs");
    let mut all: Vec<RunSummary> = Vec::new();
    let dirs: Vec<std::path::PathBuf> = match input.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => vec![runs_dir(&p.ops_dir, n)],
        None => std::fs::read_dir(&root)
            .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
            .unwrap_or_default(),
    };
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().ends_with(".summary.json")
                && let Some(s) = caster_io::opsfs::read_json::<RunSummary>(&e.path())
            {
                all.push(s);
            }
        }
    }
    all.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| a.executor.cmp(&b.executor))
            .then_with(|| a.id.cmp(&b.id))
    });
    let start = match input.cursor.as_deref() {
        Some(c) => c
            .parse::<usize>()
            .map_err(|_| CasterError::new(ErrorCode::Usage, "--cursor takes the value a previous page gave"))?,
        None => 0,
    };
    let limit = input.limit.map_or(20, |l| l.max(1) as usize);
    let mut out = ExecutorRuns::default();
    out.runs = all.iter().skip(start).take(limit).cloned().collect();
    if start + limit < all.len() {
        out.next_cursor = Some((start + limit).to_string());
    }
    Ok(out)
}

/// Registers this crate's ops, in the order of architecture §8.2.
pub fn register(r: &mut Registry) {
    r.add::<ExecutorListOp>();
    r.add::<ExecutorRunsOp>();
    r.add::<ExecutorCloneOp>();
    r.add::<ExecutorInstallOp>();
    r.add::<ExecutorSmokeOp>();
    r.add::<ExecutorFetchOp>();
    r.add::<RunOp>();
}
