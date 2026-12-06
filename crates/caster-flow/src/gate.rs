//! The gate (architecture §8.3): `gate run`, `gate wait`, `gate last`, and [`crate::gate_run`].
//!
//! **Config.** `verify`, `fast` and `fast_paths` come from the trusted config (§4.3): in the integration worktree
//! the copy committed at the integration branch's head, elsewhere (a lane) the main root's copy, never the
//! worktree's own.
//!
//! **Record.** A result is keyed by `git write-tree` of the index and by the digest of the verify command string
//! (the steps joined with ` && `), and appended to `<git-common-dir>/caster/gate.log` in the line format the
//! generated pre-commit hook writes, but only when the worktree matched the index at the end of the run (and the
//! index still held the same tree). Otherwise the record is marked `dirty` and is not logged. A fast-mode pass is
//! logged under the verify digest too, as the hook does. The ledger gets `gate.passed` or `gate.failed`, best
//! effort: the log is the record a commit looks up, and the merge re-runs the gate anyway.
//!
//! **Lanes.** In a lane worktree (a branch that `git.lane_branch_globs` recognises) `gate run` first stages every
//! change, so it tests exactly the tree `caster lane commit` will commit, and the commit's hook finds the pass.
//!
//! **Long gates** (fact V14, unverified). `gate run --detach` runs the gate as a detached `sh` runner script that
//! writes the log line itself and a `<run>.done` file; it returns `GATE_RUNNING`, and `gate wait` blocks for up to
//! 540 s per call until the result is there. Whether a detached child survives the end of a Bash tool call on
//! Windows is unverified, so the fallback is active: when `gate.verify` is a list of steps, a foreground
//! `gate run` runs steps for up to 540 s, records the finished steps against the tree, and returns `GATE_RUNNING`;
//! the next `gate run` continues from the first unfinished step. Without `--detach`, a single-command verify
//! detaches on its own only when the median of the recent full gates is above `gate.detach_after_min`.
//!
//! Files under `<git-common-dir>/caster/gate/`: `<run>.log` (the output of a run), `<run>.json`, `<run>.sh` and
//! `<run>.done` (a detached run), `steps-<worktree>.json` (the resumable progress of a worktree) and
//! `durations.json` (the last duration of each step, to stop before a step would overrun the budget).

use crate::lane;
use crate::site::{
    GIT_TIMEOUT, Site, TAIL_LINES, child_env, git_env, git_raw, git_text, sh_program, short, slash, status_word, tail,
    usage, verify_command,
};
use caster_contracts::config::ProjectConfig;
use caster_contracts::flow::{GateLast, GateMode, GateRecord, GateResult, GateRunOutput, StepTiming};
use caster_contracts::input::{GateLastInput, GateRunInput, GateWaitInput};
use caster_contracts::ledger::{Event, GateEvent, Source};
use caster_contracts::{CasterError, ErrorCode, Recovery};
use caster_io::fsx::{atomic_write, sha256_hex};
use caster_io::gatelog;
use caster_io::gitx::Git;
use caster_io::ledger::Ledger;
use caster_io::opsfs;
use caster_io::proc::{self, RunOpts};
use caster_op::{Ctx, same_path};
use caster_templates::sh_quote;
use chrono::{DateTime, Utc};
use globset::{Glob, GlobSetBuilder};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How long one foreground call of the resumable gate runs steps, and the longest `gate wait`: under the Bash
/// tool's 10-minute cap.
pub const STEP_BUDGET: Duration = Duration::from_secs(540);

/// How many recent full gates the auto-detach median looks at, and how many it needs.
const RECENT: usize = 5;
const RECENT_MIN: usize = 3;

/// How many runs' files the gate dir keeps.
const KEEP_RUNS: usize = 20;

/// How many failed runs' files the gate dir keeps besides the newest [`KEEP_RUNS`], so a failure's log outlives
/// a stretch of passing runs.
const KEEP_FAILED: usize = 20;

/// How often `gate wait` looks for a result.
const POLL: Duration = Duration::from_millis(200);

/// `<git-common-dir>/caster/gate`.
pub(crate) fn gate_dir(common: &Path) -> PathBuf {
    common.join("caster").join("gate")
}

/// A new run ID: the time, this process and a counter, so two runs never share files.
pub(crate) fn new_run_id(now: DateTime<Utc>) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}-{}",
        now.format("%Y%m%dT%H%M%SZ"),
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// The gate settings that apply in a worktree, and where they came from.
pub(crate) struct GateCfg {
    pub cfg: ProjectConfig,
    pub source: String,
}

/// The trusted gate config for a run in `top` (§4.3): the integration branch's committed copy in the integration
/// worktree, else the main root's copy.
pub(crate) fn gate_cfg(site: &Site, top: &Path) -> Result<GateCfg, CasterError> {
    if same_path(top, &site.integration) {
        let (cfg, sha) = site.committed_cfg()?;
        let source = match sha {
            Some(s) => format!("caster.toml committed on {} at {}", site.branch(), short(&s, 7)),
            None => "the main root's caster.toml (not committed on the integration branch yet)".into(),
        };
        Ok(GateCfg { cfg, source })
    } else {
        Ok(GateCfg {
            cfg: site.cfg.clone(),
            source: "the main root's caster.toml".into(),
        })
    }
}

/// What a gate run executes.
#[derive(Debug, Clone)]
pub(crate) struct Plan {
    pub mode: GateMode,
    /// The commands to run in order: the verify steps, the single verify command, or the fast command.
    pub commands: Vec<String>,
    pub digest: String,
    pub timeout: Duration,
}

/// One finished foreground run.
#[derive(Debug, Clone)]
pub(crate) struct Finished {
    pub record: GateRecord,
    pub steps: Vec<StepTiming>,
    pub log: PathBuf,
    /// The failed step: its 1-based index, its command, its status and the tail of its output.
    pub failed: Option<(usize, String, String, String)>,
}

/// The outcome of a foreground run.
#[derive(Debug, Clone)]
pub(crate) enum Outcome {
    Finished(Finished),
    /// The resumable gate stopped at the budget; `next` is the 1-based step it continues from.
    Paused {
        steps: Vec<StepTiming>,
        next: usize,
        total: usize,
        log: PathBuf,
    },
}

/// The resumable progress of one worktree.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct StepState {
    worktree: String,
    tree: String,
    verify_sha8: String,
    mode: GateMode,
    done: Vec<StepTiming>,
    updated: DateTime<Utc>,
}

/// A detached run, `<run>.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct DetachedRun {
    run: String,
    pid: u32,
    worktree: String,
    tree: String,
    mode: GateMode,
    verify_sha8: String,
    commands: Vec<String>,
    started: DateTime<Utc>,
    log: String,
    /// The ledger has the result.
    finalized: bool,
}

/// `<run>.done`, written by the runner script when it ends: `<status> <clean> <seconds> <iso-ts> <step>`.
#[derive(Debug, Clone, PartialEq)]
struct Done {
    status: i32,
    clean: bool,
    seconds: u64,
    ts: DateTime<Utc>,
    step: usize,
}

impl Done {
    fn parse(text: &str) -> Option<Self> {
        let f: Vec<&str> = text.split_whitespace().collect();
        let [status, clean, seconds, ts, step] = f.as_slice() else {
            return None;
        };
        Some(Self {
            status: status.parse().ok()?,
            clean: *clean == "1",
            seconds: seconds.parse().ok()?,
            ts: DateTime::parse_from_rfc3339(ts).ok()?.with_timezone(&Utc),
            step: step.parse().ok()?,
        })
    }
}

/// Whether every staged path matches one of the globs (`*` crosses `/`, as in the hook's `case`).
fn all_match(globs: &[String], paths: &[String]) -> Result<bool, CasterError> {
    let mut b = GlobSetBuilder::new();
    for g in globs.iter().map(|g| g.trim()).filter(|g| !g.is_empty()) {
        let glob = Glob::new(g).map_err(|e| {
            CasterError::new(
                ErrorCode::ConfigInvalid,
                format!("gate.fast_paths: {g:?} is not a glob: {}", e.kind()),
            )
        })?;
        b.add(glob);
    }
    let set = b
        .build()
        .map_err(|e| CasterError::new(ErrorCode::ConfigInvalid, format!("gate.fast_paths: {e}")))?;
    Ok(!paths.is_empty() && paths.iter().all(|p| set.is_match(p)))
}

/// The paths staged against `HEAD` (every staged path of an unborn branch).
fn staged_paths(ctx: &Ctx, top: &Path) -> Result<Vec<String>, CasterError> {
    let out = git_text(
        ctx,
        top,
        &["diff", "--cached", "--name-only", "-z", "--no-renames", "--no-ext-diff"],
    )?;
    Ok(out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect())
}

/// Whether the worktree at `top` is a lane worktree (its branch matches `git.lane_branch_globs`).
pub(crate) fn is_lane_worktree(site: &Site, git: &Git) -> Result<bool, CasterError> {
    Ok(git.current_branch()?.is_some_and(|b| site.conv.lane_kind(&b).is_some()))
}

/// The plan of a run in a worktree: the mode and commands, with the reasons in `explain`.
pub(crate) fn plan_for(
    ctx: &Ctx,
    top: &Path,
    g: &GateCfg,
    fast: bool,
    full: bool,
    explain: &mut Vec<String>,
) -> Result<Plan, CasterError> {
    let gate = &g.cfg.gate;
    let steps: Vec<String> = gate.verify.steps().into_iter().map(str::to_string).collect();
    if steps.is_empty() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            "[gate] verify is not set in the trusted caster.toml",
        )
        .with_run("caster config explain gate.verify"));
    }
    let verify = verify_command(&gate.verify);
    let digest = gatelog::verify_digest(&verify);
    let fast_cmd = gate.fast.trim().to_string();
    explain.push(format!("config: {}", g.source));
    explain.push(format!("verify: {verify} (digest {digest})"));
    let mode = if full {
        explain.push("mode: full (--full)".into());
        GateMode::Full
    } else if fast {
        if fast_cmd.is_empty() {
            explain.push("mode: full: --fast was asked, but gate.fast is empty".into());
            GateMode::Full
        } else {
            explain.push("mode: fast (--fast)".into());
            GateMode::Fast
        }
    } else if fast_cmd.is_empty() {
        explain.push("mode: full: gate.fast is empty".into());
        GateMode::Full
    } else {
        let staged = staged_paths(ctx, top)?;
        if staged.is_empty() {
            explain.push("mode: full: nothing is staged".into());
            GateMode::Full
        } else if all_match(&gate.fast_paths, &staged)? {
            explain.push(format!(
                "mode: fast: every staged path ({}) matches gate.fast_paths",
                staged.len()
            ));
            GateMode::Fast
        } else {
            explain.push(format!(
                "mode: full: not every staged path ({}) matches gate.fast_paths",
                staged.len()
            ));
            GateMode::Full
        }
    };
    let commands = match mode {
        GateMode::Fast => vec![fast_cmd],
        _ => steps,
    };
    explain.push(format!("runs: {}", commands.join(" ; then ")));
    Ok(Plan {
        mode,
        commands,
        digest,
        timeout: timeout_of(&g.cfg),
    })
}

/// `gate.timeout_min` as a duration (at least one minute).
pub(crate) fn timeout_of(cfg: &ProjectConfig) -> Duration {
    Duration::from_secs(u64::from(cfg.gate.timeout_min.max(1)) * 60)
}

/// The median duration of the recent full gates for this verify digest, from `gate.log`.
fn recent_median(common: &Path, digest: &str) -> Option<u64> {
    let text = std::fs::read(gatelog::path(common)).ok()?;
    let mut secs: Vec<u64> = String::from_utf8_lossy(&text)
        .lines()
        .filter_map(gatelog::parse_line)
        .filter(|r| r.mode == GateMode::Full && r.verify_sha8 == digest)
        .map(|r| r.seconds)
        .collect();
    if secs.len() < RECENT_MIN {
        return None;
    }
    let start = secs.len().saturating_sub(RECENT);
    let mut recent = secs.split_off(start);
    recent.sort_unstable();
    Some(recent[recent.len() / 2])
}

/// The newest record for a tree under a verify digest, pass or fail.
pub(crate) fn last_record(common: &Path, tree: &str, digest: &str) -> Option<GateRecord> {
    let text = std::fs::read(gatelog::path(common)).ok()?;
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(gatelog::parse_line)
        .rfind(|r| r.tree == tree && r.verify_sha8 == digest)
}

/// The newest pass for a tree under any verify digest (a hook installed for an older verify).
pub(crate) fn any_pass(common: &Path, tree: &str) -> Option<GateRecord> {
    let text = std::fs::read(gatelog::path(common)).ok()?;
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(gatelog::parse_line)
        .rfind(|r| r.tree == tree && r.result == GateResult::Pass)
}

/// Whether the worktree matches the index and the index still holds `tree`.
fn clean_at(git: &Git, tree: &str) -> Result<bool, CasterError> {
    Ok(git.worktree_matches_index()? && git.write_tree()? == tree)
}

/// Builds the record of a finished run, logs it when the worktree is clean, and writes the ledger event.
#[allow(clippy::too_many_arguments)]
fn record_result(
    ctx: &Ctx,
    git: &Git,
    common: &Path,
    plan: &Plan,
    tree: &str,
    passed: bool,
    seconds: u64,
    ts: DateTime<Utc>,
    clean: bool,
) -> Result<GateRecord, CasterError> {
    let mut r = GateRecord::default();
    r.result = if passed { GateResult::Pass } else { GateResult::Fail };
    r.tree = tree.to_string();
    r.mode = plan.mode;
    r.seconds = seconds;
    r.ts = ts;
    r.verify_sha8 = plan.digest.clone();
    r.dirty = !clean;
    if clean {
        gatelog::append(common, &r)?;
    }
    ledger_event(ctx, git.toplevel(), &r);
    Ok(r)
}

/// `gate.passed` or `gate.failed` in the project's ledger, when there is a project. Best effort (module docs).
fn ledger_event(ctx: &Ctx, top: &Path, r: &GateRecord) {
    let Ok(p) = ctx.project() else {
        return;
    };
    let mut ev = GateEvent::default();
    ev.id = lane::recorded_id(&p.ops_dir, top);
    ev.dir = slash(top);
    ev.record = r.clone();
    let event = if r.result == GateResult::Pass {
        Event::GatePassed(ev)
    } else {
        Event::GateFailed(ev)
    };
    let src = Source::cli("gate.run", crate::site::caller_role(ctx));
    if let Ok(l) = Ledger::open(&p.ops_dir) {
        let _ = l.append_at(ctx.now(), event, src);
    }
}

/// The resumable state file of a worktree.
fn state_path(common: &Path, top: &Path) -> PathBuf {
    let key = sha256_hex(slash(top).to_lowercase().as_bytes());
    gate_dir(common).join(format!("steps-{}.json", &key[..12]))
}

/// The last known duration of each step, by the digest of its command.
fn durations_path(common: &Path) -> PathBuf {
    gate_dir(common).join("durations.json")
}

fn step_key(cmd: &str) -> String {
    gatelog::verify_digest(cmd)
}

/// Runs the plan's commands in the foreground in the worktree of `git`, then records the result.
///
/// With a `budget`, the run is resumable (module docs): it continues from the worktree's saved progress for the
/// same tree and verify digest, saves the progress after each step, and pauses before a step when the budget is
/// spent or the step's last known duration would overrun it. At least one step runs per call.
pub(crate) fn run_steps(
    ctx: &Ctx,
    git: &Git,
    common: &Path,
    plan: &Plan,
    tree: &str,
    budget: Option<Duration>,
) -> Result<Outcome, CasterError> {
    let top = git.toplevel().to_path_buf();
    let dir = gate_dir(common);
    std::fs::create_dir_all(&dir).map_err(|e| io_err("cannot create", &dir, &e))?;
    prune(&dir);
    let run = new_run_id(ctx.now());
    let log = dir.join(format!("{run}.log"));
    let state_file = state_path(common, &top);
    let mut state = StepState::default();
    if budget.is_some()
        && let Some(s) = opsfs::read_json::<StepState>(&state_file)
        && s.tree == tree
        && s.verify_sha8 == plan.digest
        && s.mode == plan.mode
        && s.done.len() < plan.commands.len()
        && s.done.iter().all(|t| t.ok)
    {
        state = s;
    }
    state.worktree = slash(&top);
    state.tree = tree.to_string();
    state.verify_sha8 = plan.digest.clone();
    state.mode = plan.mode;
    let mut durations: BTreeMap<String, u64> = opsfs::read_json(&durations_path(common)).unwrap_or_default();
    let mut text = String::new();
    let started = Instant::now();
    let first = state.done.len();
    let total = plan.commands.len();
    for (i, cmd) in plan.commands.iter().enumerate().skip(first) {
        if let Some(b) = budget
            && i > first
        {
            let spent = started.elapsed();
            let estimate = Duration::from_secs(durations.get(&step_key(cmd)).copied().unwrap_or(0));
            if spent >= b || spent + estimate > b {
                write_log(&log, &text);
                if !clean_at(git, tree)? {
                    let _ = std::fs::remove_file(&state_file);
                    return Err(CasterError::new(
                        ErrorCode::DirtyTree,
                        "the worktree changed while the gate ran, so its progress cannot be kept; stage every \
                         change (git add --all) and run the gate again",
                    )
                    .with_run("caster gate run"));
                }
                return Ok(Outcome::Paused {
                    steps: state.done,
                    next: i + 1,
                    total,
                    log,
                });
            }
        }
        let _ = writeln!(text, "caster: step {}/{total}: {cmd}", i + 1);
        let t0 = Instant::now();
        let out = crate::site::run_sh(ctx, &top, cmd, plan.timeout)?;
        let secs = t0.elapsed().as_secs_f64();
        text.push_str(&out.stdout);
        text.push_str(&out.stderr);
        let _ = writeln!(text, "caster: step {} ended: {}", i + 1, status_word(&out));
        durations.insert(step_key(cmd), secs.round() as u64);
        let mut timing = StepTiming::default();
        timing.name = cmd.clone();
        timing.seconds = (secs * 10.0).round() / 10.0;
        timing.ok = out.success();
        state.done.push(timing);
        state.updated = ctx.now();
        let _ = opsfs::write_json(&durations_path(common), &durations);
        if !out.success() {
            let _ = std::fs::remove_file(&state_file);
            write_log(&log, &text);
            let clean = clean_at(git, tree)?;
            let seconds = total_seconds(&state.done);
            let record = record_result(ctx, git, common, plan, tree, false, seconds, ctx.now(), clean)?;
            return Ok(Outcome::Finished(Finished {
                record,
                steps: state.done,
                log,
                failed: Some((i + 1, cmd.clone(), status_word(&out), tail(&out, TAIL_LINES))),
            }));
        }
        if budget.is_some() && i + 1 < total {
            let _ = opsfs::write_json(&state_file, &state);
        }
    }
    let _ = std::fs::remove_file(&state_file);
    write_log(&log, &text);
    let clean = clean_at(git, tree)?;
    let seconds = total_seconds(&state.done);
    let record = record_result(ctx, git, common, plan, tree, true, seconds, ctx.now(), clean)?;
    Ok(Outcome::Finished(Finished {
        record,
        steps: state.done,
        log,
        failed: None,
    }))
}

fn total_seconds(steps: &[StepTiming]) -> u64 {
    steps.iter().map(|s| s.seconds).sum::<f64>().round() as u64
}

fn write_log(path: &Path, text: &str) {
    let _ = atomic_write(path, text.as_bytes());
}

fn io_err(what: &str, p: &Path, e: &std::io::Error) -> CasterError {
    CasterError::new(ErrorCode::Io, format!("{what} {}: {}", p.display(), e.kind()))
}

/// Whether a run's files record a failure: a `.done` with a nonzero status, or a step its log says ended badly.
fn run_failed(dir: &Path, run: &str) -> bool {
    if let Some(d) = read_done(&dir.join(format!("{run}.done"))) {
        return d.status != 0;
    }
    let Ok(text) = std::fs::read_to_string(dir.join(format!("{run}.log"))) else {
        return false;
    };
    text.lines().any(|l| {
        l.strip_prefix("caster: step ")
            .and_then(|r| r.split_once(" ended: "))
            .is_some_and(|(_, st)| st.trim() != "exit 0")
    }) || text.lines().any(|l| l.starts_with(HOOK_FAIL_MARK))
}

/// The first line of the log `lane commit` keeps when a commit's own hook ran the gate and refused it.
pub(crate) const HOOK_FAIL_MARK: &str = "caster: the pre-commit hook refused the commit";

/// Removes the files of all but the newest [`KEEP_RUNS`] runs and the newest [`KEEP_FAILED`] failed ones older
/// than those, leaving runs that have not ended.
fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut logs: Vec<(std::time::SystemTime, String)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let run = name.strip_suffix(".log")?.to_string();
            let t = e.metadata().and_then(|m| m.modified()).ok()?;
            Some((t, run))
        })
        .collect();
    if logs.len() <= KEEP_RUNS {
        return;
    }
    logs.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut failed_kept = 0;
    for (_, run) in logs.into_iter().skip(KEEP_RUNS) {
        let meta = dir.join(format!("{run}.json"));
        if meta.exists() && !dir.join(format!("{run}.done")).exists() {
            continue;
        }
        if failed_kept < KEEP_FAILED && run_failed(dir, &run) {
            failed_kept += 1;
            continue;
        }
        for ext in ["log", "json", "sh", "done"] {
            let _ = std::fs::remove_file(dir.join(format!("{run}.{ext}")));
        }
    }
}

/// The sh script a detached run executes (module docs). It runs the commands in order, then appends the
/// `gate.log` line when the worktree matches the index and the index still holds the tree, as the pre-commit
/// hook does, and writes `<run>.done` last.
///
/// The script sends its own output to `<run>.log` before anything else: on Windows the log handle a detached
/// child inherits is append-only, which the MSYS `sh` of Git for Windows cannot write to.
fn runner_script(top: &Path, common: &Path, run: &str, plan: &Plan, tree: &str) -> String {
    let dir = gate_dir(common);
    let done = slash(&dir.join(format!("{run}.done")));
    let log = slash(&dir.join(format!("{run}.log")));
    let log_dir = slash(&common.join("caster"));
    let gate_log = slash(&gatelog::path(common));
    let mode = match plan.mode {
        GateMode::Fast => "fast",
        _ => "full",
    };
    let total = plan.commands.len();
    let mut s = String::new();
    s.push_str("#!/bin/sh\n");
    let _ = writeln!(
        s,
        "# caster detached gate {run}: written by `caster gate run --detach`; `caster gate wait` reads its result."
    );
    let _ = writeln!(s, "exec >>{} 2>&1", sh_quote(&log));
    let _ = writeln!(s, "cd {} || exit 1", sh_quote(&slash(top)));
    let _ = writeln!(s, "caster_tree={}", sh_quote(tree));
    s.push_str("caster_start=$(date +%s)\ncaster_status=0\ncaster_step=0\n");
    for (i, cmd) in plan.commands.iter().enumerate() {
        let n = i + 1;
        let _ = writeln!(s, "if [ \"$caster_status\" -eq 0 ]; then");
        let _ = writeln!(s, "  caster_step={n}");
        let _ = writeln!(s, "  echo {}", sh_quote(&format!("caster: step {n}/{total}: {cmd}")));
        let _ = writeln!(s, "  sh -c {} </dev/null", sh_quote(cmd));
        s.push_str("  caster_status=$?\n");
        let _ = writeln!(s, "  echo \"caster: step {n} ended: exit $caster_status\"");
        s.push_str("fi\n");
    }
    s.push_str("caster_end=$(date +%s)\n");
    s.push_str("caster_ts=$(date -u +%Y-%m-%dT%H:%M:%SZ)\n");
    s.push_str("caster_secs=$((caster_end - caster_start))\n");
    s.push_str("caster_clean=0\n");
    s.push_str(
        "if git --no-optional-locks diff --quiet && \
         [ -z \"$(git --no-optional-locks ls-files --others --exclude-standard)\" ] && \
         [ \"$(git --no-optional-locks write-tree)\" = \"$caster_tree\" ]; then\n  caster_clean=1\nfi\n",
    );
    s.push_str("if [ \"$caster_status\" -eq 0 ]; then caster_result=pass; else caster_result=fail; fi\n");
    s.push_str("if [ \"$caster_clean\" -eq 1 ]; then\n");
    let _ = writeln!(s, "  mkdir -p {} &&", sh_quote(&log_dir));
    let _ = writeln!(
        s,
        "    printf '%s %s %s %s %s %s\\n' \"$caster_result\" \"$caster_tree\" {mode} \"$caster_secs\" \"$caster_ts\" {} >>{}",
        sh_quote(&plan.digest),
        sh_quote(&gate_log)
    );
    s.push_str("fi\n");
    let _ = writeln!(
        s,
        "printf '%s %s %s %s %s\\n' \"$caster_status\" \"$caster_clean\" \"$caster_secs\" \"$caster_ts\" \"$caster_step\" >{} &&",
        sh_quote(&format!("{done}.tmp"))
    );
    let _ = writeln!(s, "  mv -f {} {}", sh_quote(&format!("{done}.tmp")), sh_quote(&done));
    s.push_str("exit \"$caster_status\"\n");
    s
}

/// Starts a detached run and returns its meta.
fn spawn_detached(ctx: &Ctx, git: &Git, common: &Path, plan: &Plan, tree: &str) -> Result<DetachedRun, CasterError> {
    let top = git.toplevel().to_path_buf();
    let dir = gate_dir(common);
    std::fs::create_dir_all(&dir).map_err(|e| io_err("cannot create", &dir, &e))?;
    prune(&dir);
    let run = new_run_id(ctx.now());
    let script = dir.join(format!("{run}.sh"));
    let log = dir.join(format!("{run}.log"));
    atomic_write(&script, runner_script(&top, common, &run, plan, tree).as_bytes())?;
    let mut meta = DetachedRun {
        run: run.clone(),
        pid: 0,
        worktree: slash(&top),
        tree: tree.to_string(),
        mode: plan.mode,
        verify_sha8: plan.digest.clone(),
        commands: plan.commands.clone(),
        started: ctx.now(),
        log: slash(&log),
        finalized: false,
    };
    let meta_path = dir.join(format!("{run}.json"));
    opsfs::write_json(&meta_path, &meta)?;
    let opts = RunOpts {
        cwd: Some(top.clone()),
        timeout: None,
        env: child_env(ctx),
        stdin: None,
    };
    let script_arg = slash(&script);
    meta.pid = proc::spawn_detached(sh_program(), &[script_arg.as_str()], &opts, &log)?;
    opsfs::write_json(&meta_path, &meta)?;
    Ok(meta)
}

/// The newest detached run of a worktree.
fn newest_run(common: &Path, top: &Path) -> Option<(PathBuf, DetachedRun)> {
    let dir = gate_dir(common);
    let rd = std::fs::read_dir(&dir).ok()?;
    let mut runs: Vec<(DateTime<Utc>, std::time::SystemTime, PathBuf, DetachedRun)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = p.file_name()?.to_string_lossy().into_owned();
            if !name.ends_with(".json") || name.starts_with("steps-") || name == "durations.json" {
                return None;
            }
            let meta: DetachedRun = opsfs::read_json(&p)?;
            if meta.run.is_empty() || !same_path(Path::new(&meta.worktree), top) {
                return None;
            }
            let t = e.metadata().and_then(|m| m.modified()).ok()?;
            Some((meta.started, t, p, meta))
        })
        .collect();
    runs.sort_by_key(|r| (r.0, r.1));
    runs.pop().map(|(_, _, p, m)| (p, m))
}

/// The result of a detached run that has ended, as a record; the ledger event is written once.
fn finalize(ctx: &Ctx, git: &Git, meta_path: &Path, meta: &mut DetachedRun, done: &Done) -> GateRecord {
    let mut r = GateRecord::default();
    r.result = if done.status == 0 {
        GateResult::Pass
    } else {
        GateResult::Fail
    };
    r.tree = meta.tree.clone();
    r.mode = meta.mode;
    r.seconds = done.seconds;
    r.ts = done.ts;
    r.verify_sha8 = meta.verify_sha8.clone();
    r.dirty = !done.clean;
    if !meta.finalized {
        ledger_event(ctx, git.toplevel(), &r);
        meta.finalized = true;
        let _ = opsfs::write_json(meta_path, meta);
    }
    r
}

/// The error of a failed gate: the step (always named, `1 of 1` for a single command), its status, the kept log
/// and the tail of the output.
pub(crate) fn gate_failed(
    step: usize,
    total: usize,
    cmd: &str,
    status: &str,
    log: &Path,
    tail_text: &str,
) -> CasterError {
    let mut msg = format!("the gate failed at step {step} of {total} ({status}): {cmd}");
    let _ = write!(msg, "; log {}", slash(log));
    if !tail_text.is_empty() {
        let _ = write!(msg, "\n{tail_text}");
    }
    CasterError::new(ErrorCode::GateFailed, msg).with_run("caster gate run --explain")
}

/// The output of a finished run, or the error of a failed one.
fn finished_output(f: Finished, total: usize, explain: Vec<String>) -> Result<GateRunOutput, CasterError> {
    if let Some((step, cmd, status, tail_text)) = &f.failed {
        return Err(gate_failed(*step, total, cmd, status, &f.log, tail_text));
    }
    let mut out = GateRunOutput::default();
    let mut explain = explain;
    if f.record.dirty {
        explain.push(
            "not recorded: the worktree differed from the index, so this result cannot be reused; stage every \
             change and run the gate again"
                .into(),
        );
    }
    out.record = Some(f.record);
    out.steps = f.steps;
    out.log = Some(slash(&f.log));
    out.explain = explain;
    Ok(out)
}

/// `gate run` (architecture §8.3).
pub(crate) fn run_op(ctx: &Ctx, input: GateRunInput) -> Result<GateRunOutput, CasterError> {
    let site = Site::open(ctx)?;
    let git = site.here()?;
    let top = git.toplevel().to_path_buf();
    let common = git.common_dir()?;
    let g = gate_cfg(&site, &top)?;
    let mut explain: Vec<String> = Vec::new();
    let lane = !input.hook && is_lane_worktree(&site, &git)?;
    if lane {
        explain.push("staging: every change of the lane worktree, the tree `caster lane commit` commits".into());
        if !input.explain && !ctx.plan_only() {
            git_text(ctx, &top, &["add", "--all", "--", "."])?;
        }
    }
    let plan = plan_for(ctx, &top, &g, input.fast, input.full, &mut explain)?;
    let tree = git.write_tree()?;
    explain.push(format!("tree: {}", short(&tree, 7)));
    let resumable = plan.commands.len() > 1 && !input.hook;
    let median = recent_median(&common, &plan.digest);
    let threshold = u64::from(g.cfg.gate.detach_after_min) * 60;
    let detach = if input.hook {
        false
    } else if input.detach {
        explain.push("detach: --detach".into());
        true
    } else if let Some(m) = median.filter(|m| *m > threshold) {
        if resumable {
            explain.push(format!(
                "detach: no: the recent full gates take {m} s (median) but verify has steps, so the resumable \
                 foreground gate runs ({} s per call)",
                STEP_BUDGET.as_secs()
            ));
            false
        } else {
            explain.push(format!(
                "detach: the recent full gates take {m} s (median), over gate.detach_after_min ({threshold} s)"
            ));
            true
        }
    } else {
        false
    };
    if resumable && !detach {
        explain.push(format!(
            "resumable: steps run for up to {} s per call, and the next call continues",
            STEP_BUDGET.as_secs()
        ));
    }
    // A full request takes only a full pass: the fast pass of a docs-only commit never stands in for the verify.
    let existing = gatelog::find_pass_for(&common, &tree, &plan.digest, plan.mode);
    if existing.is_none()
        && plan.mode == GateMode::Full
        && let Some(f) = gatelog::find_pass(&common, &tree, &plan.digest)
    {
        explain.push(format!(
            "recorded: only a {} pass exists for this tree, which does not answer a full gate",
            mode_word(f.mode)
        ));
    }
    if input.explain || ctx.plan_only() {
        if let Some(r) = &existing {
            explain.push(format!(
                "recorded: a pass for this tree already exists ({} s)",
                r.seconds
            ));
        }
        let mut out = GateRunOutput::default();
        out.record = existing;
        out.explain = explain;
        return Ok(out);
    }
    if let Some(r) = existing {
        explain.push("recorded: a pass for this tree already exists, so the gate did not run again".into());
        let mut out = GateRunOutput::default();
        out.record = Some(r);
        out.explain = explain;
        return Ok(out);
    }
    if detach {
        let meta = spawn_detached(ctx, &git, &common, &plan, &tree)?;
        let cmd = format!("caster gate wait --timeout {}", STEP_BUDGET.as_secs());
        return Err(CasterError::new(
            ErrorCode::GateRunning,
            format!(
                "the {} gate runs detached as {} for tree {} (log {}); wait for it with: {cmd}",
                mode_word(plan.mode),
                meta.run,
                short(&tree, 7),
                meta.log
            ),
        )
        .with_run(&cmd)
        .with_recovery(Recovery::Run { command: cmd.clone() }));
    }
    let budget = resumable.then_some(STEP_BUDGET);
    match run_steps(ctx, &git, &common, &plan, &tree, budget)? {
        Outcome::Finished(f) => finished_output(f, plan.commands.len(), explain),
        Outcome::Paused {
            steps,
            next,
            total,
            log,
        } => Err(paused(&steps, next, total, &tree, &log, "caster gate run")),
    }
}

/// The `GATE_RUNNING` of a paused resumable gate; `rerun` continues it.
fn paused(steps: &[StepTiming], next: usize, total: usize, tree: &str, log: &Path, rerun: &str) -> CasterError {
    let secs = total_seconds(steps);
    CasterError::new(
        ErrorCode::GateRunning,
        format!(
            "the gate passed steps 1-{} of {total} for tree {} ({secs} s so far, log {}); run `{rerun}` to continue \
             from step {next}",
            next - 1,
            short(tree, 7),
            slash(log)
        ),
    )
    .with_run(rerun)
    .with_recovery(Recovery::Run { command: rerun.into() })
}

/// What waiting on a detached run came to.
enum Waited {
    Done(Done),
    /// Still running at the deadline.
    Running,
}

/// Waits until the detached run `meta` ends or the deadline passes. A runner that died without a result is
/// `GATE_FAILED`, naming its log.
fn wait_detached(meta: &DetachedRun, done_path: &Path, deadline: Instant) -> Result<Waited, CasterError> {
    loop {
        if let Some(d) = read_done(done_path) {
            return Ok(Waited::Done(d));
        }
        if meta.pid != 0 && !proc::pid_alive(meta.pid) {
            // The runner may have written its result just before it ended.
            if let Some(d) = read_done(done_path) {
                return Ok(Waited::Done(d));
            }
            return Err(CasterError::new(
                ErrorCode::GateFailed,
                format!(
                    "the detached gate {} ended without a result; see its log {}",
                    meta.run, meta.log
                ),
            )
            .with_run("caster gate run --detach"));
        }
        if Instant::now() >= deadline {
            return Ok(Waited::Running);
        }
        std::thread::sleep(POLL);
    }
}

/// The `GATE_FAILED` of a detached run that ended badly: its step, from `<run>.done`, and the tail of its log.
fn detached_failed(meta: &DetachedRun, done: &Done) -> CasterError {
    let log = PathBuf::from(&meta.log);
    let total = meta.commands.len();
    let step = done.step.clamp(1, total.max(1));
    let cmd = meta.commands.get(step - 1).cloned().unwrap_or_default();
    let tail_text = std::fs::read_to_string(&log)
        .map(|t| {
            let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
            lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n")
        })
        .unwrap_or_default();
    gate_failed(step, total, &cmd, &format!("exit {}", done.status), &log, &tail_text)
}

/// The `DIRTY_TREE` of a gate that passed but left the worktree different from the index (a file a step writes
/// that git does not ignore): the pass is not recorded, so the commit's own hook would run the gate again.
fn changed_by_gate(ctx: &Ctx, top: &Path, tree: &str) -> CasterError {
    let status = git_text(ctx, top, &["status", "--porcelain", "--untracked-files=all"]).unwrap_or_default();
    let paths: Vec<&str> = status.lines().map(|l| l.get(3..).unwrap_or(l).trim()).take(5).collect();
    let what = if paths.is_empty() {
        "the index moved".to_string()
    } else {
        paths.join(", ")
    };
    CasterError::new(
        ErrorCode::DirtyTree,
        format!(
            "the gate passed for tree {}, but it changed the worktree ({what}), so the pass is not recorded and \
             the commit's hook would run the gate again; have the gate leave no file git does not ignore",
            short(tree, 7)
        ),
    )
    .with_run("git status --porcelain")
}

/// The gate `lane commit` passes before it commits (architecture §8.3), so the commit's hook finds the pass and
/// git's own timeout never covers a long gate. The mode follows `gate.fast_paths`, and a recorded pass answers it
/// only under `gate run`'s rule: a full request takes only a full pass (the hook, which accepts either, then finds
/// it). Otherwise it waits on a detached run of this worktree for the tree, in a mode that answers the request,
/// that has not ended, or runs the gate: a verify with steps as the resumable
/// foreground gate, a single command in the foreground, or detached and waited on when the recent gates take
/// longer than `gate.detach_after_min`. A call waits or runs steps for at most [`STEP_BUDGET`]; when the gate
/// needs more, the error is `GATE_RUNNING` and names what to run next (`rerun`, or `caster gate wait` first). A
/// failed run is `GATE_FAILED` with its step, its kept log and the log's tail.
pub(crate) fn ensure_pass(
    ctx: &Ctx,
    git: &Git,
    common: &Path,
    g: &GateCfg,
    tree: &str,
    rerun: &str,
) -> Result<GateRecord, CasterError> {
    let top = git.toplevel().to_path_buf();
    let mut explain = Vec::new();
    let plan = plan_for(ctx, &top, g, false, false, &mut explain)?;
    // A full request takes only a full pass, as under `gate run`: a fast pass recorded for this tree (a
    // `gate run --fast`) never stands in for the full verify.
    if let Some(r) = gatelog::find_pass_for(common, tree, &plan.digest, plan.mode) {
        return Ok(r);
    }
    let deadline = Instant::now() + STEP_BUDGET;
    let pending = newest_run(common, &top).filter(|(_, m)| {
        m.tree == tree
            && m.verify_sha8 == plan.digest
            && (plan.mode == GateMode::Fast || m.mode == GateMode::Full)
            && !gate_dir(common).join(format!("{}.done", m.run)).exists()
            && (m.pid == 0 || proc::pid_alive(m.pid))
    });
    let resumable = plan.commands.len() > 1;
    let threshold = u64::from(g.cfg.gate.detach_after_min) * 60;
    let slow = recent_median(common, &plan.digest).is_some_and(|m| m > threshold);
    let detached = match pending {
        Some(p) => Some(p),
        None if !resumable && slow => {
            let meta = spawn_detached(ctx, git, common, &plan, tree)?;
            Some((gate_dir(common).join(format!("{}.json", meta.run)), meta))
        }
        None => None,
    };
    if let Some((meta_path, mut meta)) = detached {
        let done_path = gate_dir(common).join(format!("{}.done", meta.run));
        let done = match wait_detached(&meta, &done_path, deadline)? {
            Waited::Done(d) => d,
            Waited::Running => {
                let wait = format!("caster gate wait --timeout {}", STEP_BUDGET.as_secs());
                return Err(CasterError::new(
                    ErrorCode::GateRunning,
                    format!(
                        "the gate for tree {} runs detached as {} (log {}) and had not ended after {} s; run \
                         `{wait}` until it passes, then `{rerun}`",
                        short(tree, 7),
                        meta.run,
                        meta.log,
                        STEP_BUDGET.as_secs()
                    ),
                )
                .with_run(&wait)
                .with_recovery(Recovery::Run { command: wait.clone() }));
            }
        };
        let record = finalize(ctx, git, &meta_path, &mut meta, &done);
        if record.result != GateResult::Pass {
            return Err(detached_failed(&meta, &done));
        }
        if record.dirty {
            return Err(changed_by_gate(ctx, &top, tree));
        }
        return Ok(record);
    }
    let budget = resumable.then_some(STEP_BUDGET);
    match run_steps(ctx, git, common, &plan, tree, budget)? {
        Outcome::Finished(f) => {
            if let Some((step, cmd, status, tail_text)) = &f.failed {
                return Err(gate_failed(*step, plan.commands.len(), cmd, status, &f.log, tail_text));
            }
            if f.record.dirty {
                return Err(changed_by_gate(ctx, &top, tree));
            }
            Ok(f.record)
        }
        Outcome::Paused {
            steps,
            next,
            total,
            log,
        } => Err(paused(&steps, next, total, tree, &log, rerun)),
    }
}

pub(crate) fn mode_word(m: GateMode) -> &'static str {
    match m {
        GateMode::Fast => "fast",
        _ => "full",
    }
}

/// `gate wait`: blocks until the newest detached run of this worktree ends, for up to `timeout` seconds.
pub(crate) fn wait_op(ctx: &Ctx, input: GateWaitInput) -> Result<GateRunOutput, CasterError> {
    let secs = input.timeout.clamp(1, STEP_BUDGET.as_secs());
    let site = Site::open(ctx)?;
    let git = site.here()?;
    let top = git.toplevel().to_path_buf();
    let common = git.common_dir()?;
    let Some((meta_path, mut meta)) = newest_run(&common, &top) else {
        if state_path(&common, &top).exists() {
            return Err(CasterError::new(
                ErrorCode::GateRunning,
                "no detached gate runs here, but a resumable gate has steps left; run it again to continue",
            )
            .with_run("caster gate run"));
        }
        return Err(
            CasterError::new(ErrorCode::GateMissing, "no detached gate was started in this worktree")
                .with_run("caster gate run --detach"),
        );
    };
    let done_path = gate_dir(&common).join(format!("{}.done", meta.run));
    let deadline = Instant::now() + Duration::from_secs(secs);
    let done = match wait_detached(&meta, &done_path, deadline)? {
        Waited::Done(d) => d,
        Waited::Running => {
            let cmd = format!("caster gate wait --timeout {}", STEP_BUDGET.as_secs());
            return Err(CasterError::new(
                ErrorCode::GateRunning,
                format!(
                    "the detached gate {} is still running after {secs} s (log {}); wait again with: {cmd}",
                    meta.run, meta.log
                ),
            )
            .with_run(&cmd)
            .with_recovery(Recovery::Run { command: cmd.clone() }));
        }
    };
    let record = finalize(ctx, &git, &meta_path, &mut meta, &done);
    if record.result != GateResult::Pass {
        return Err(detached_failed(&meta, &done));
    }
    let mut out = GateRunOutput::default();
    if record.dirty {
        out.explain.push(
            "not recorded: the worktree differed from the index when the gate ended, so this result cannot be \
             reused"
                .into(),
        );
    }
    out.record = Some(record);
    out.run = Some(meta.run.clone());
    out.log = Some(meta.log.clone());
    Ok(out)
}

fn read_done(p: &Path) -> Option<Done> {
    Done::parse(&std::fs::read_to_string(p).ok()?)
}

/// `gate last`: the newest record for a tree (the index's, by default) under the trusted verify digest.
pub(crate) fn last_op(ctx: &Ctx, input: GateLastInput) -> Result<GateLast, CasterError> {
    let site = Site::open(ctx)?;
    let git = site.here()?;
    let top = git.toplevel().to_path_buf();
    let common = git.common_dir()?;
    let g = gate_cfg(&site, &top)?;
    let verify = verify_command(&g.cfg.gate.verify);
    let digest = gatelog::verify_digest(&verify);
    let tree = match input.tree.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        None => git.write_tree()?,
        Some(t) => {
            if t.starts_with('-') || t.contains(['\n', '\0']) {
                return Err(usage(format!("{t:?} is not a tree")));
            }
            let spec = format!("{t}^{{tree}}");
            let out = git_raw(ctx, &top, &["rev-parse", "--verify", "--quiet", &spec])?;
            if !out.success() {
                return Err(CasterError::new(
                    ErrorCode::NotFound,
                    format!("{t} does not name a tree in this repository"),
                ));
            }
            out.stdout.trim().to_string()
        }
    };
    let mut out = GateLast::default();
    out.record = last_record(&common, &tree, &digest);
    out.tree = tree;
    Ok(out)
}

/// The public gate of [`crate::gate_run`]: one foreground run of `verify` (or, in fast mode, of the project's
/// `gate.fast`) in `dir`, recorded under the digest of `verify`. It always runs, except from a git hook (`hook`),
/// where a pass already logged for the staged tree is returned as is, as the generated hook does. A failed run
/// keeps its log; `checked` makes it `GATE_FAILED`, naming the step, the log and its tail, else it is returned
/// as the `fail` record.
pub(crate) fn gate_run_impl(
    ctx: &Ctx,
    dir: &Path,
    mode: GateMode,
    verify: &str,
    hook: bool,
    checked: bool,
) -> Result<GateRecord, CasterError> {
    let verify = verify.trim();
    if verify.is_empty() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            "the gate has no verify command ([gate] verify)",
        ));
    }
    let git = Git::open_with(dir, git_env(ctx))?.with_timeout(GIT_TIMEOUT);
    let common = git.common_dir()?;
    let cfg = ctx.project.as_ref().map(|p| p.config.clone()).unwrap_or_default();
    let digest = gatelog::verify_digest(verify);
    let fast = cfg.gate.fast.trim();
    let command = if mode == GateMode::Fast && !fast.is_empty() {
        fast.to_string()
    } else {
        verify.to_string()
    };
    let plan = Plan {
        mode,
        commands: vec![command],
        digest: digest.clone(),
        timeout: timeout_of(&cfg),
    };
    let tree = git.write_tree()?;
    if hook && let Some(r) = gatelog::find_pass(&common, &tree, &digest) {
        return Ok(r);
    }
    match run_steps(ctx, &git, &common, &plan, &tree, None)? {
        Outcome::Finished(f) => match &f.failed {
            Some((step, cmd, status, tail_text)) if checked => {
                Err(gate_failed(*step, 1, cmd, status, &f.log, tail_text))
            }
            _ => Ok(f.record),
        },
        Outcome::Paused { .. } => Err(CasterError::new(ErrorCode::Internal, "a gate without a budget paused")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::flow::GateMode;
    use caster_op::fakes;
    use caster_op::{Capabilities, ConfigSource, EnvFacts, ProjectHandle};
    use caster_testkit::FixtureRepo;
    use std::collections::BTreeMap as Map;

    fn ctx_for(repo: &FixtureRepo) -> Ctx {
        let mut ctx = fakes::ctx(repo.root());
        let vars: Map<String, String> = repo
            .git_env()
            .vars()
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
            .collect();
        ctx.env = EnvFacts::from_vars(vars, false, false);
        ctx.caps = Capabilities::all();
        let p = caster_core::config::Project::load(&repo.root().join("caster.toml")).unwrap();
        ctx.project = Some(ProjectHandle::new(
            p.cfg,
            ConfigSource::MainRoot,
            p.root,
            p.main_root,
            repo.scratch().join("ops"),
        ));
        ctx
    }

    #[test]
    fn gate_resumable_steps() {
        const BUDGET: Duration = Duration::from_secs(5);
        let cfg = "schema = 1\n[project]\nid = \"fixture\"\n[gate]\n\
                   verify = [\"echo one >> steps.out\", \"sleep 6 && echo two >> steps.out\", \"echo three >> steps.out\"]\n";
        let repo = FixtureRepo::new("main").config(cfg);
        std::fs::write(repo.root().join(".gitignore"), "steps.out\n").unwrap();
        repo.git(&["add", ".gitignore"]);
        let ctx = ctx_for(&repo);
        let site = Site::open(&ctx).unwrap();
        let git = site.here().unwrap();
        let top = git.toplevel().to_path_buf();
        let common = git.common_dir().unwrap();
        let g = gate_cfg(&site, &top).unwrap();
        let mut explain = Vec::new();
        let plan = plan_for(&ctx, &top, &g, false, true, &mut explain).unwrap();
        assert_eq!(plan.commands.len(), 3);
        let tree = git.write_tree().unwrap();

        // A budget of a few seconds, which step 1 stays well within even on a loaded machine (where starting a shell
        // can take a second): step 1 runs, step 2 runs past the budget, step 3 waits for the next call.
        let first = run_steps(&ctx, &git, &common, &plan, &tree, Some(BUDGET)).unwrap();
        let Outcome::Paused { steps, next, total, .. } = first else {
            panic!("the first call pauses: {first:?}");
        };
        assert_eq!((steps.len(), next, total), (2, 3, 3));
        assert!(state_path(&common, &top).is_file(), "the progress is saved");
        assert!(gatelog::find_pass(&common, &tree, &plan.digest).is_none());
        let ran = std::fs::read_to_string(repo.root().join("steps.out")).unwrap();
        assert_eq!(ran, "one\ntwo\n");

        // The next call continues from step 3 and records the pass for the tree.
        let second = run_steps(&ctx, &git, &common, &plan, &tree, Some(BUDGET)).unwrap();
        let Outcome::Finished(f) = second else {
            panic!("the second call finishes: {second:?}");
        };
        assert!(f.failed.is_none());
        assert_eq!(f.record.result, GateResult::Pass);
        assert_eq!(f.record.mode, GateMode::Full);
        assert_eq!(f.steps.len(), 3, "the record covers every step");
        assert!(!f.record.dirty);
        assert_eq!(gatelog::find_pass(&common, &tree, &plan.digest), Some(f.record.clone()));
        assert!(!state_path(&common, &top).exists(), "the progress is cleared");
        let ran = std::fs::read_to_string(repo.root().join("steps.out")).unwrap();
        assert_eq!(ran, "one\ntwo\nthree\n", "no step ran twice");

        // Another tree starts over; step 2's known duration (6 s) now stops the call before it.
        repo.write("more.txt", "x\n");
        repo.git(&["add", "more.txt"]);
        let tree2 = git.write_tree().unwrap();
        let third = run_steps(&ctx, &git, &common, &plan, &tree2, Some(BUDGET)).unwrap();
        let Outcome::Paused { steps, next, .. } = third else {
            panic!("the third call pauses: {third:?}");
        };
        assert_eq!((steps.len(), next), (1, 2));
        // Back on the first tree, the progress saved for the second one is not reused.
        repo.git(&["rm", "-q", "--cached", "more.txt"]);
        std::fs::remove_file(repo.root().join("more.txt")).unwrap();
        let fourth = run_steps(&ctx, &git, &common, &plan, &tree, Some(BUDGET)).unwrap();
        let Outcome::Paused { steps, next, .. } = fourth else {
            panic!("the fourth call pauses: {fourth:?}");
        };
        assert_eq!((steps.len(), next), (1, 2), "progress for another tree is not reused");
    }

    #[test]
    fn gate_runner_script_writes_the_hook_line() {
        let plan = Plan {
            mode: GateMode::Fast,
            commands: vec!["echo it's ok".into(), "true".into()],
            digest: gatelog::verify_digest("make check"),
            timeout: Duration::from_secs(60),
        };
        let s = runner_script(
            Path::new("/w/lane one"),
            Path::new("/w/.git"),
            "r1",
            &plan,
            "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
        );
        assert!(s.starts_with("#!/bin/sh\n"));
        assert!(s.contains("exec >>'/w/.git/caster/gate/r1.log' 2>&1\ncd '/w/lane one' || exit 1"));
        assert!(s.contains(r"sh -c 'echo it'\''s ok' </dev/null"));
        assert!(s.contains("\"$caster_tree\" fast \"$caster_secs\""));
        assert!(s.contains(&format!("'{}' >>'/w/.git/caster/gate.log'", plan.digest)));
        assert!(s.ends_with("exit \"$caster_status\"\n"));
    }

    #[test]
    fn gate_done_file_parses() {
        let d = Done::parse("0 1 12 2026-11-01T14:02:11Z 3\n").unwrap();
        assert_eq!((d.status, d.clean, d.seconds, d.step), (0, true, 12, 3));
        assert!(Done::parse("0 1 12 yesterday 3").is_none());
        assert!(Done::parse("").is_none());
    }

    #[test]
    fn gate_fast_paths_match_like_the_hook() {
        let globs = vec!["**/*.md".to_string(), "docs/**".to_string()];
        let p = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        assert!(all_match(&globs, &p(&["README.md", "a/b/c.md", "docs/x/y.html"])).unwrap());
        assert!(!all_match(&globs, &p(&["README.md", "src/main.rs"])).unwrap());
        assert!(
            !all_match(&globs, &[]).unwrap(),
            "nothing staged is not a docs-only change"
        );
        let e = all_match(&["a[".to_string()], &p(&["a"])).unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigInvalid);
    }

    #[test]
    fn gate_prune_keeps_failed_runs_past_the_newest() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let old = std::time::SystemTime::now() - Duration::from_secs(3600);
        // 30 runs: the 5 oldest failed (a step ended badly, a `.done` with a nonzero status, a refused commit).
        for i in 0..30u32 {
            let run = format!("r{i:02}");
            let text = match i {
                0 | 1 => "caster: step 1/1: x\ncaster: step 1 ended: exit 3\n".to_string(),
                2 => {
                    std::fs::write(dir.join(format!("{run}.done")), "1 1 3 2026-11-01T14:02:11Z 1\n").unwrap();
                    std::fs::write(dir.join(format!("{run}.json")), "{}").unwrap();
                    "caster: step 1/1: x\n".to_string()
                }
                3 => format!("{HOOK_FAIL_MARK} (tree abc, exit 1)\n"),
                4 => "caster: step 1/2: x\ncaster: step 1 ended: timed out\n".to_string(),
                _ => "caster: step 1/1: x\ncaster: step 1 ended: exit 0\n".to_string(),
            };
            let log = dir.join(format!("{run}.log"));
            std::fs::write(&log, text).unwrap();
            let t = old + Duration::from_secs(u64::from(i));
            std::fs::File::options()
                .write(true)
                .open(&log)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        prune(dir);
        let left: Vec<String> = (0..30u32)
            .map(|i| format!("r{i:02}"))
            .filter(|r| dir.join(format!("{r}.log")).exists())
            .collect();
        let mut want: Vec<String> = (0..5u32).map(|i| format!("r{i:02}")).collect();
        want.extend((10..30u32).map(|i| format!("r{i:02}")));
        assert_eq!(left, want, "the newest 20 and every older failed run stay");
        assert!(
            dir.join("r02.done").exists(),
            "a failed detached run keeps all its files"
        );
    }

    #[test]
    fn gate_paused_and_failed_errors_say_what_to_run() {
        let mut t = StepTiming::default();
        t.seconds = 12.0;
        t.ok = true;
        let rerun = "caster lane commit Q3 -m 'work'";
        let e = paused(
            &[t],
            2,
            3,
            "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
            Path::new("/g/r.log"),
            rerun,
        );
        assert_eq!(e.code, ErrorCode::GateRunning);
        assert!(
            e.message.contains(&format!("run `{rerun}` to continue from step 2")),
            "{}",
            e.message
        );
        let e = gate_failed(2, 3, "cargo test", "exit 101", Path::new("/g/r.log"), "boom");
        assert_eq!(e.code, ErrorCode::GateFailed);
        assert_eq!(
            e.message,
            "the gate failed at step 2 of 3 (exit 101): cargo test; log /g/r.log\nboom"
        );
    }
}
