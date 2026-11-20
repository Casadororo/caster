//! [`ClaudeAgents`]: the agent steps brief, build and review as `claude -p` sessions (docs/design/engine.md §3.3).
//!
//! **A start** prepares the step through ops (`lane plan` for a build, `review packet` for a review, `brief new`
//! and the plan entry for a brief), writes the step's contract to `@ops/engine/contracts/<kind>.md`, picks the
//! session's UUID, writes the one-time step token of §5 (`caster_hooks::files::write_step_token`), and spawns
//! `caster_claude::headless::spawn` on a thread of its own. The thread watches the run: a stop kills its process
//! tree, and so does a stall (no stream line for `lane.stall_min`); the role's `timeout_min` runs from the step's
//! start. The thread sends how the run ended on a channel, which [`Agents::poll`] reads.
//!
//! **An end** is applied through ops on the engine's thread: `lane report` with a build's final message, `review
//! record` with a review's structured output (its `id`, `sha` and `reviewer` filled in when empty), and for a
//! brief, the text written to its working copy, `brief lint`, then `brief commit`. An output that an op refuses
//! goes back to the session once by `--resume`, with the reason; so do a brief's lint findings, once. A stall is
//! resumed once with "Continue where you stopped." and `CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1`. A result with
//! `is_error`, a `subtype` other than `success`, a second stall, a second refusal or the timeout fail the step.
//! Every run's `total_cost_usd` and `usage` add up to the step's cost.
//!
//! **After a restart** a step whose process still runs is followed by its pid: a thread waits for the process to
//! end (killing it on a stall, the timeout or a stop), then reads the `result` line of the step's JSONL, which
//! the process writes itself ([`headless::final_result`]). A lost step whose JSONL already ends with its result is
//! applied rather than resumed.

use crate::agents::{AgentEnd, AgentPoll, AgentTask, Agents, process_matches, process_started};
use crate::engine::role_model;
use caster_claude::headless::{self, StepControl, StepOutcome, StepResult, StepSpec};
use caster_contracts::engine::{StepAgent, StepCost, StepKind, StepRecord};
use caster_contracts::ledger::Role;
use caster_contracts::{CasterError, ErrorCode};
use caster_hooks::files::StepToken;
use caster_op::Ctx;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The message that resumes a step after a stall, a lost process or a stop (engine §4.4).
pub const CONTINUE: &str = "Continue where you stopped.";

/// The tools a role that writes nothing never gets (engine §3.3: roles outside a worktree).
const WRITE_TOOLS: &[&str] = &["Write", "Edit", "MultiEdit", "NotebookEdit"];

/// How long a start waits for the spawned process's pid.
const PID_WAIT: Duration = Duration::from_secs(20);
/// How often a run's thread looks at its process.
const WATCH: Duration = Duration::from_millis(50);
/// How long a cancel waits for the killed run's thread.
const CANCEL_WAIT: Duration = Duration::from_secs(20);
/// The most characters of a model's text quoted in an error.
const QUOTE: usize = 300;

/// The `Agents` of the shipped engine: each brief, build and review step is a `claude -p` session.
#[derive(Debug)]
pub struct ClaudeAgents {
    /// The `claude` program: the user config's `[claude] cli`. Tests give the `fake-exec` binary.
    pub cli: String,
    /// Overrides `lane.stall_min`, for tests.
    pub stall: Option<Duration>,
    /// Overrides `roles.<role>.timeout_min`, for tests.
    pub timeout: Option<Duration>,
    running: BTreeMap<String, Session>,
}

impl ClaudeAgents {
    pub fn new(cli: impl Into<String>) -> Self {
        Self {
            cli: cli.into(),
            stall: None,
            timeout: None,
            running: BTreeMap::new(),
        }
    }

    /// The agents of a context: `[claude] cli` of its user config.
    pub fn from_ctx(ctx: &Ctx) -> Self {
        Self::new(ctx.user.claude.cli.clone())
    }
}

/// The `--allowedTools` of a role: the `tools:` of its plugin agent, without the writing tools for every role
/// but the lane and the fixer, which write inside their worktree (engine §3.3).
pub fn role_tools(role: Role) -> Result<Vec<String>, CasterError> {
    let name = role
        .agent_name()
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, format!("{} is not an agent role", role.as_str())))?;
    let writes = matches!(role, Role::Lane | Role::Fixer);
    Ok(caster_templates::agent_tools(name)?
        .into_iter()
        .filter(|t| writes || !WRITE_TOOLS.contains(&t.as_str()))
        .collect())
}

/// The schema of a brief step's structured output.
pub fn brief_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"brief": {"type": "string", "description": "The whole brief, from its title line."}},
        "required": ["brief"],
        "additionalProperties": false
    })
}

/// The `--json-schema` of a kind: `caster.review/1` for a review, `{brief}` for a brief, none for a build.
fn schema_of(kind: StepKind) -> Option<String> {
    match kind {
        StepKind::Review => caster_contracts::schema::schema(caster_contracts::review::REVIEW_CONTRACT)
            .and_then(|s| serde_json::to_string(&s).ok()),
        StepKind::Brief => Some(brief_schema().to_string()),
        _ => None,
    }
}

/// How one run of a step's session ended.
#[derive(Debug, Clone, PartialEq)]
enum Run {
    Finished(Box<StepResult>),
    /// No stream line for the stall time: its process tree was killed.
    Stalled,
    /// Past the role's timeout: its process tree was killed.
    TimedOut,
    /// A stop killed it.
    Stopped,
    Failed(String),
}

/// What the end of a run asks for.
enum Next {
    Running,
    Relaunched(StepAgent),
    Ended(AgentEnd),
}

/// Why an output was not applied.
enum Problem {
    /// The op refused the output: it goes back once.
    Refused(String),
    /// A brief's lint findings: they go back once.
    Lint(String),
    /// Anything else fails the step.
    Fail(String),
}

/// A step's session in this process.
#[derive(Debug)]
struct Session {
    /// The spec of the step's first run; every resume derives from it.
    spec: StepSpec,
    control: StepControl,
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<Run>,
    /// A run's end, read while a start waited for the pid, or known without a run.
    early: Option<Run>,
    thread: Option<JoinHandle<()>>,
    /// The step's deadline: the role's timeout from the step's start.
    deadline: Instant,
    stall: Duration,
    stalls: u32,
    refused: u32,
    lint_rounds: u32,
    cost: Option<StepCost>,
}

impl Session {
    fn new(spec: StepSpec, deadline: Instant, stall: Duration) -> Self {
        let (_, rx) = mpsc::channel();
        Self {
            spec,
            control: StepControl::new(),
            stop: Arc::new(AtomicBool::new(false)),
            rx,
            early: None,
            thread: None,
            deadline,
            stall,
            stalls: 0,
            refused: 0,
            lint_rounds: 0,
            cost: None,
        }
    }

    /// Spawns a run of `spec` (the first, or a resume) on a thread of its own.
    fn launch(&mut self, spec: StepSpec) {
        let (tx, rx) = mpsc::channel();
        let control = StepControl::new();
        let (stop, stall, deadline) = (Arc::clone(&self.stop), self.stall, self.deadline);
        let watched = control.clone();
        self.thread = Some(std::thread::spawn(move || {
            let _ = tx.send(watch(spec, &watched, &stop, stall, deadline));
        }));
        self.control = control;
        self.rx = rx;
        self.early = None;
    }

    /// Follows a process an earlier engine started, by its pid, until it ends.
    fn follow(&mut self, pid: u32, pid_started: Option<u64>) {
        let (tx, rx) = mpsc::channel();
        let (stop, stall, deadline) = (Arc::clone(&self.stop), self.stall, self.deadline);
        let jsonl = self.spec.jsonl.clone();
        self.thread = Some(std::thread::spawn(move || {
            let _ = tx.send(follow(pid, pid_started, &jsonl, &stop, stall, deadline));
        }));
        self.rx = rx;
        self.early = None;
    }

    /// The pid of the run just launched, once it is known; the run's end when it ended without one.
    fn wait_pid(&mut self) -> Result<u32, Run> {
        let until = Instant::now() + PID_WAIT;
        loop {
            if let Some(pid) = self.control.pid() {
                return Ok(pid);
            }
            match self.rx.recv_timeout(Duration::from_millis(10)) {
                Ok(run) => return Err(run),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Run::Failed("the step's thread ended without a word".into()));
                }
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= until => {
                    self.stop.store(true, Ordering::SeqCst);
                    self.control.cancel();
                    return Err(Run::Failed(format!(
                        "claude gave no process within {} s",
                        PID_WAIT.as_secs()
                    )));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn add_cost(&mut self, r: &StepResult) {
        let c = self.cost.get_or_insert_with(StepCost::default);
        c.usd_estimate += r.total_cost_usd;
        if let Some(u) = &r.usage {
            c.input += u.input + u.cache_write;
            c.output += u.output;
            c.cache_read += u.cache_read;
        }
    }

    /// Stops the session's run, waiting a bounded time for its thread.
    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.control.cancel();
        if let Some(t) = self.thread.take() {
            let until = Instant::now() + CANCEL_WAIT;
            while !t.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// One run, on its thread: `headless::spawn` on a thread of its own, watched for a stop and a stall.
fn watch(mut spec: StepSpec, control: &StepControl, stop: &AtomicBool, stall: Duration, deadline: Instant) -> Run {
    spec.timeout = deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(100));
    let (tx, rx) = mpsc::channel();
    let spawned = control.clone();
    std::thread::spawn(move || {
        let _ = tx.send(headless::spawn(&spec, &spawned));
    });
    let stall_ms = u64::try_from(stall.as_millis()).unwrap_or(u64::MAX);
    let (mut stalled, mut stopped) = (false, false);
    let outcome = loop {
        match rx.recv_timeout(WATCH) {
            Ok(outcome) => break outcome,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Run::Failed("the step's spawn ended without an outcome".into());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if control.is_cancelled() {
            continue;
        }
        if stop.load(Ordering::SeqCst) {
            stopped = true;
            control.cancel();
        } else if control.pid().is_some() && unix_ms().saturating_sub(control.last_line_ms()) > stall_ms {
            stalled = true;
            control.cancel();
        }
    };
    match outcome {
        Ok(StepOutcome::Finished(r)) => Run::Finished(r),
        Ok(StepOutcome::TimedOut) => Run::TimedOut,
        Ok(_) if stalled && !stopped => Run::Stalled,
        Ok(_) => Run::Stopped,
        Err(e) => Run::Failed(format!("{}: {}", e.code.as_str(), e.message)),
    }
}

/// A process an earlier engine started, on its thread: waited for by pid (its JSONL growing is its stream), then
/// its result read from the JSONL.
fn follow(
    pid: u32,
    pid_started: Option<u64>,
    jsonl: &Path,
    stop: &AtomicBool,
    stall: Duration,
    deadline: Instant,
) -> Run {
    let len = || std::fs::metadata(jsonl).map_or(0, |m| m.len());
    let (mut seen, mut moved) = (len(), Instant::now());
    let kill = |then: Run| {
        headless::kill_tree(pid);
        let until = Instant::now() + Duration::from_secs(10);
        while process_matches(Some(pid), pid_started) && Instant::now() < until {
            std::thread::sleep(WATCH);
        }
        then
    };
    while process_matches(Some(pid), pid_started) {
        if stop.load(Ordering::SeqCst) {
            return kill(Run::Stopped);
        }
        if Instant::now() >= deadline {
            return kill(Run::TimedOut);
        }
        let now = len();
        if now != seen {
            (seen, moved) = (now, Instant::now());
        } else if moved.elapsed() > stall {
            return kill(Run::Stalled);
        }
        std::thread::sleep(WATCH);
    }
    match headless::final_result(jsonl) {
        Some(r) => Run::Finished(Box::new(r)),
        None => Run::Failed("the agent's process ended without a result line in its stream".into()),
    }
}

/// A path with forward slashes.
fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The first line of a text, at most [`QUOTE`] characters.
fn quote(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default().trim();
    let mut out: String = line.chars().take(QUOTE).collect();
    if line.chars().count() > QUOTE {
        out.push_str("...");
    }
    out
}

fn minutes(n: u32) -> Duration {
    Duration::from_secs(u64::from(n.max(1)) * 60)
}

/// A fresh session UUID (version 4) from the operating system's random source.
fn session_uuid() -> Result<String, CasterError> {
    let hex: Vec<char> = caster_adopt::try_nonce()?.chars().collect();
    if hex.len() < 32 {
        return Err(CasterError::new(
            ErrorCode::Internal,
            "the session ID has too few random digits",
        ));
    }
    let variant = ['8', '9', 'a', 'b'][hex[16].to_digit(16).unwrap_or(0) as usize % 4];
    let s = |a: usize, b: usize| hex[a..b].iter().collect::<String>();
    Ok(format!(
        "{}-{}-4{}-{variant}{}-{}",
        s(0, 8),
        s(8, 12),
        s(13, 16),
        s(17, 20),
        s(20, 32)
    ))
}

/// Runs an op through the registry; its data.
fn op(ctx: &Ctx, name: &str, input: Value) -> Result<Value, CasterError> {
    caster::registry().run_json(ctx, name, input).map(|r| r.json)
}

/// Whether an op's error is about the model's output (it goes back to the session) rather than about the
/// project or the machine (it fails the step).
fn about_output(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::ReviewInvalid
            | ErrorCode::ReportInvalid
            | ErrorCode::BriefLint
            | ErrorCode::SecretDetected
            | ErrorCode::Usage
    )
}

fn refused_or_fail(what: &str, e: CasterError, again: &str) -> Problem {
    if about_output(e.code) {
        Problem::Refused(format!("`caster {what}` refused your output: {}. {again}", e.message))
    } else {
        Problem::Fail(format!("{what}: {}: {}", e.code.as_str(), e.message))
    }
}

/// The working copy of a slice's brief: `<paths.briefs>/<ID>.md` in the integration worktree (`git.
/// integration_worktree`, else the main checkout), where `brief new`, `brief lint` and `brief commit` find it.
fn brief_file(ctx: &Ctx, id: &str) -> Result<PathBuf, CasterError> {
    let p = ctx.project()?;
    let iw = p.config.git.integration_worktree.trim();
    let integration = if iw.is_empty() {
        p.main_root.clone()
    } else {
        p.main_root.join(iw)
    };
    let briefs = p
        .config
        .paths
        .briefs
        .trim()
        .trim_end_matches(['/', '\\'])
        .replace('\\', "/");
    Ok(integration.join(format!("{briefs}/{id}.md")))
}

/// The slice's plan entry (`slice show`), as JSON.
fn plan_entry(ctx: &Ctx, id: &str) -> Value {
    op(ctx, "slice.show", json!({"id": id}))
        .map(|d| d["planned"].clone())
        .unwrap_or(Value::Null)
}

/// The prompt of a brief step: the slice's plan entry and the sections of its brief, as `brief new` wrote them
/// (or as an earlier attempt left them).
fn brief_prompt(id: &str, entry: &Value, skeleton: &str) -> String {
    let title = entry["title"].as_str().unwrap_or_default();
    let list = |key: &str| {
        entry[key]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "none".into())
    };
    format!(
        "Write the brief of slice {id}: {title}.\n\n\
         Its plan entry:\n- depends on: {}\n- touches: {}\n- gate: {}\n\n\
         Fill in every section of this skeleton, keeping its title line and its mode comment, and return the \
         whole brief as your structured output:\n\n{skeleton}",
        list("depends"),
        list("touches"),
        entry["gate"]
            .as_str()
            .filter(|g| !g.is_empty())
            .unwrap_or("the project's"),
    )
}

/// What a step starts with: its prompt.
fn prompt_for(ctx: &Ctx, kind: StepKind, id: &str) -> Result<String, CasterError> {
    match kind {
        StepKind::Build => Ok(op(ctx, "lane.plan", json!({"id": id}))?["prompt"]
            .as_str()
            .unwrap_or_default()
            .to_string()),
        StepKind::Review => Ok(op(ctx, "review.packet", json!({"id": id}))?["prompt"]
            .as_str()
            .unwrap_or_default()
            .to_string()),
        StepKind::Brief => {
            let file = brief_file(ctx, id)?;
            if !file.is_file() {
                op(ctx, "brief.new", json!({"id": id}))?;
            }
            let skeleton = std::fs::read_to_string(&file).map_err(|e| {
                CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", file.display(), e.kind()))
            })?;
            Ok(brief_prompt(id, &plan_entry(ctx, id), &skeleton))
        }
        other => Err(CasterError::new(
            ErrorCode::Usage,
            format!("{} is not an agent step of this caster", other.as_str()),
        )),
    }
}

/// Writes the contract of a kind to `@ops/engine/contracts/<kind>.md`; its path.
fn write_contract(ops: &Path, kind: StepKind) -> Result<PathBuf, CasterError> {
    let text = caster_templates::engine_contract(kind.as_str())?;
    let path = caster_state::engine::dir(ops)
        .join("contracts")
        .join(format!("{}.md", kind.as_str()));
    caster_io::fsx::atomic_write(&path, text.as_bytes())?;
    Ok(path)
}

/// A scratch file of a step beside its record: `steps/<step>.<suffix>`.
fn scratch(ctx: &Ctx, step: &str, suffix: &str, text: &str) -> Result<PathBuf, CasterError> {
    let path = caster_state::engine::steps_dir(&ctx.project()?.ops_dir).join(format!("{step}.{suffix}"));
    caster_io::fsx::atomic_write(&path, text.as_bytes())?;
    Ok(path)
}

/// The spec of a step's first run, rebuilt from its record (a step this process did not start).
fn spec_from_record(
    agents: &ClaudeAgents,
    ctx: &Ctx,
    rec: &StepRecord,
) -> Result<(StepSpec, Duration, Instant), CasterError> {
    let p = ctx.project()?;
    let agent = rec.agent.clone().unwrap_or_default();
    let role = rec.kind.role().unwrap_or(agent.role);
    let rm = role_model(&p.config, role);
    let mut spec = StepSpec::from_env(&ctx.env);
    spec.cli = agents.cli.clone();
    spec.role = role;
    spec.model = if agent.model.is_empty() {
        rm.model.clone()
    } else {
        agent.model.clone()
    };
    spec.session_id = agent.session_id.clone();
    spec.cwd = PathBuf::from(&agent.cwd);
    spec.max_turns = rm.max_turns.max(1);
    spec.json_schema = schema_of(rec.kind);
    spec.contract = Some(write_contract(&p.ops_dir, rec.kind)?);
    spec.allowed_tools = role_tools(role)?;
    spec.jsonl = caster_state::engine::stream_path(&p.ops_dir, &rec.step);
    spec.step = rec.step.clone();
    let timeout = agents.timeout.unwrap_or_else(|| minutes(rm.timeout_min));
    let ran = rec
        .started_at
        .map(|s| (ctx.now() - s).to_std().unwrap_or_default())
        .unwrap_or_default();
    let deadline = Instant::now() + timeout.saturating_sub(ran);
    let stall = agents.stall.unwrap_or_else(|| minutes(p.config.lane.stall_min));
    Ok((spec, stall, deadline))
}

impl ClaudeAgents {
    /// The agent of a run just launched: the record's (or the task's), with the run's pid.
    fn agent_of(base: &StepAgent, pid: u32) -> StepAgent {
        let mut a = base.clone();
        a.pid = Some(pid);
        a.pid_started = process_started(pid);
        a
    }

    /// Launches a resume of the session and returns the step's agent with its new process.
    fn relaunch(s: &mut Session, base: &StepAgent, message: &str, interrupted: bool) -> Next {
        let spec = s.spec.resumed(message, interrupted);
        s.launch(spec);
        let mut base = base.clone();
        base.session_id = s.spec.session_id.clone();
        match s.wait_pid() {
            Ok(pid) => Next::Relaunched(Self::agent_of(&base, pid)),
            Err(run) => {
                s.early = Some(run);
                Next::Running
            }
        }
    }

    /// Applies a finished run's output through ops; the step's result line.
    fn apply(ctx: &Ctx, rec: &StepRecord, r: &StepResult) -> Result<String, Problem> {
        let id = rec.slice.clone().unwrap_or_default();
        match rec.kind {
            StepKind::Build => Self::apply_build(ctx, rec, &id, r),
            StepKind::Review => Self::apply_review(ctx, rec, &id, r),
            StepKind::Brief => Self::apply_brief(ctx, rec, &id, r),
            other => Err(Problem::Fail(format!("{} is not an agent step", other.as_str()))),
        }
    }

    fn apply_build(ctx: &Ctx, rec: &StepRecord, id: &str, r: &StepResult) -> Result<String, Problem> {
        const AGAIN: &str = "End with the lane report of your contract as your final message, and nothing else.";
        let text = r.result.trim();
        if text.is_empty() {
            return Err(Problem::Refused(format!("Your final message was empty. {AGAIN}")));
        }
        let fail = |e: CasterError| Problem::Fail(format!("{}: {}", e.code.as_str(), e.message));
        let file = scratch(ctx, &rec.step, "report.md", text).map_err(fail)?;
        let mut here = ctx.clone();
        if let Some(a) = rec.agent.as_ref().filter(|a| !a.cwd.is_empty()) {
            here.cwd = PathBuf::from(&a.cwd);
        }
        let out = op(&here, "lane.report", json!({"id": id, "file": file}))
            .map_err(|e| refused_or_fail("lane report", e, AGAIN))?;
        let report = &out["report"];
        let sha: String = report["sha"].as_str().unwrap_or_default().chars().take(7).collect();
        Ok(format!(
            "build {id}: report recorded (accepted {}, commit {})",
            report["accepted"].as_str().unwrap_or("?"),
            if sha.is_empty() { "none" } else { &sha }
        ))
    }

    fn apply_review(ctx: &Ctx, rec: &StepRecord, id: &str, r: &StepResult) -> Result<String, Problem> {
        const AGAIN: &str = "Return the corrected caster.review/1 object as your structured output.";
        let Some(mut review) = r.structured_output.clone().filter(Value::is_object) else {
            return Err(Problem::Refused(format!(
                "Your session ended without a structured output object. {AGAIN}"
            )));
        };
        let empty = |v: &Value, key: &str| v[key].as_str().is_none_or(|s| s.trim().is_empty());
        if empty(&review, "id") {
            review["id"] = json!(id);
        }
        if empty(&review, "sha") {
            let mut plan = ctx.clone();
            plan.opts.plan = true;
            let packet = op(&plan, "review.packet", json!({"id": id}))
                .map_err(|e| Problem::Fail(format!("review packet: {}: {}", e.code.as_str(), e.message)))?;
            review["sha"] = packet["sha"].clone();
        }
        if empty(&review, "reviewer")
            && let Some(a) = &rec.agent
        {
            review["reviewer"] = json!(a.model);
        }
        let fail = |e: CasterError| Problem::Fail(format!("{}: {}", e.code.as_str(), e.message));
        let file = scratch(ctx, &rec.step, "review.json", &review.to_string()).map_err(fail)?;
        let out = op(ctx, "review.record", json!({"id": id, "file": file}))
            .map_err(|e| refused_or_fail("review record", e, AGAIN))?;
        let sha: String = out["sha"].as_str().unwrap_or_default().chars().take(7).collect();
        Ok(format!(
            "review {id}: {} at {sha}, {} finding(s)",
            review["verdict"].as_str().unwrap_or("recorded"),
            out["findings"].as_u64().unwrap_or(0)
        ))
    }

    fn apply_brief(ctx: &Ctx, _rec: &StepRecord, id: &str, r: &StepResult) -> Result<String, Problem> {
        const AGAIN: &str = r#"Return the whole corrected brief as your structured output: {"brief": "<the brief>"}."#;
        let text = r
            .structured_output
            .as_ref()
            .and_then(|v| v["brief"].as_str())
            .map(str::trim)
            .filter(|t| !t.is_empty());
        let Some(text) = text else {
            return Err(Problem::Refused(format!(
                "Your session ended without the brief's text in its structured output. {AGAIN}"
            )));
        };
        let fail = |e: CasterError| Problem::Fail(format!("{}: {}", e.code.as_str(), e.message));
        let file = brief_file(ctx, id).map_err(fail)?;
        caster_io::fsx::atomic_write(&file, format!("{text}\n").as_bytes()).map_err(fail)?;
        let lint = op(ctx, "brief.lint", json!({"id": id})).map_err(|e| refused_or_fail("brief lint", e, AGAIN))?;
        let findings: Vec<String> = lint["briefs"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|b| b["findings"].as_array().cloned().unwrap_or_default())
            .map(|f| {
                let line = f["line"].as_u64().map(|l| format!(" line {l}")).unwrap_or_default();
                format!(
                    "- {}{line}: {}",
                    f["rule"].as_str().unwrap_or("?"),
                    f["message"].as_str().unwrap_or_default()
                )
            })
            .collect();
        if !findings.is_empty() {
            return Err(Problem::Lint(format!(
                "`caster brief lint {id}` found {} problem(s) in the brief you returned:\n{}\n{AGAIN}",
                findings.len(),
                findings.join("\n")
            )));
        }
        let title = plan_entry(ctx, id)["title"]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or("the brief")
            .to_string();
        let out = op(ctx, "brief.commit", json!({"ids": [id], "summary": title}))
            .map_err(|e| Problem::Fail(format!("brief commit: {}: {}", e.code.as_str(), e.message)))?;
        let sha: String = out["sha"].as_str().unwrap_or_default().chars().take(7).collect();
        Ok(format!("brief {id}: written, lint clean, committed {sha}"))
    }

    /// What the end of a run asks for: an applied output, a resume, or a failure.
    fn on_run(&mut self, ctx: &Ctx, rec: &StepRecord, run: Run) -> Next {
        let Some(s) = self.running.get_mut(&rec.step) else {
            return Next::Ended(AgentEnd::failed("the step's session is gone"));
        };
        if let Some(t) = s.thread.take() {
            let _ = t.join();
        }
        let base = rec.agent.clone().unwrap_or_default();
        let ended = |s: &Session, mut end: AgentEnd, session: Option<&str>| {
            end.cost = s.cost.clone();
            end.session_id = session.filter(|x| !x.is_empty()).map(str::to_string);
            Next::Ended(end)
        };
        match run {
            Run::Finished(r) => {
                s.add_cost(&r);
                // The session the CLI reports is the one to resume.
                if !r.session_id.trim().is_empty() {
                    s.spec.session_id = r.session_id.clone();
                }
                if !r.ok() {
                    let what = if r.is_error && r.subtype == "success" {
                        "is_error".to_string()
                    } else {
                        format!("{}{}", r.subtype, if r.is_error { ", is_error" } else { "" })
                    };
                    let mut msg = format!("the session ended with {what}");
                    if let Some(code) = r.exit_code.filter(|c| *c != 0) {
                        msg.push_str(&format!(" (exit {code})"));
                    }
                    let said = quote(&r.result);
                    if !said.is_empty() {
                        msg.push_str(&format!(": {said}"));
                    }
                    return ended(s, AgentEnd::failed(msg), Some(&r.session_id));
                }
                match Self::apply(ctx, rec, &r) {
                    Ok(line) => ended(s, AgentEnd::done(line), Some(&r.session_id)),
                    Err(Problem::Refused(msg)) if s.refused == 0 => {
                        s.refused += 1;
                        Self::relaunch(s, &base, &msg, false)
                    }
                    Err(Problem::Lint(msg)) if s.lint_rounds == 0 => {
                        s.lint_rounds += 1;
                        Self::relaunch(s, &base, &msg, false)
                    }
                    Err(Problem::Refused(msg) | Problem::Lint(msg)) => ended(
                        s,
                        AgentEnd::failed(format!(
                            "the output still fails after it was sent back once: {}",
                            quote(&msg)
                        )),
                        Some(&r.session_id),
                    ),
                    Err(Problem::Fail(msg)) => ended(s, AgentEnd::failed(msg), Some(&r.session_id)),
                }
            }
            Run::Stalled if s.stalls == 0 => {
                s.stalls += 1;
                Self::relaunch(s, &base, CONTINUE, true)
            }
            Run::Stalled => ended(
                s,
                AgentEnd::failed(format!(
                    "stalled twice: no stream line for {} s, again after its one resume",
                    s.stall.as_secs()
                )),
                None,
            ),
            Run::TimedOut => ended(
                s,
                AgentEnd::failed("timed out: past roles.<role>.timeout_min; its process tree was killed"),
                None,
            ),
            Run::Stopped => ended(s, AgentEnd::failed("stopped"), None),
            Run::Failed(msg) => ended(s, AgentEnd::failed(msg), None),
        }
    }
}

impl Agents for ClaudeAgents {
    fn start(&mut self, ctx: &Ctx, task: &AgentTask) -> Result<StepAgent, CasterError> {
        let p = ctx.project()?.clone();
        let role = task.role;
        let rm = role_model(&p.config, role).clone();
        let slice = task.slice.clone().unwrap_or_default();
        let mut spec = StepSpec::from_env(&ctx.env);
        spec.cli = self.cli.clone();
        spec.role = role;
        spec.model = task.model.clone();
        spec.cwd = task.cwd.clone();
        spec.max_turns = rm.max_turns.max(1);
        spec.allowed_tools = role_tools(role)?;
        spec.json_schema = schema_of(task.kind);
        spec.prompt = prompt_for(ctx, task.kind, &slice)?;
        spec.contract = Some(write_contract(&p.ops_dir, task.kind)?);
        spec.jsonl = task.stream.clone();
        spec.step = task.step.clone();
        spec.session_id = session_uuid()?;
        let nonce = caster_adopt::try_nonce()?;
        let token = StepToken::for_step(&task.step, role, &slice, &fwd(&task.cwd), ctx.now());
        let token_file = caster_hooks::files::write_step_token(&p.ops_dir, &nonce, &token)?;
        spec.step_token = nonce;
        let timeout = self.timeout.unwrap_or_else(|| minutes(rm.timeout_min));
        let stall = self.stall.unwrap_or_else(|| minutes(p.config.lane.stall_min));
        let mut s = Session::new(spec.clone(), Instant::now() + timeout, stall);
        s.launch(spec.clone());
        let pid = match s.wait_pid() {
            Ok(pid) => pid,
            Err(run) => {
                let _ = std::fs::remove_file(&token_file);
                let why = match run {
                    Run::Failed(m) => m,
                    other => format!("{other:?}"),
                };
                return Err(CasterError::new(
                    ErrorCode::ProviderUnavailable,
                    format!("claude did not start: {why}"),
                ));
            }
        };
        let mut agent = StepAgent::default();
        agent.role = role;
        agent.model = task.model.clone();
        agent.session_id = spec.session_id.clone();
        agent.cwd = fwd(&task.cwd);
        let agent = Self::agent_of(&agent, pid);
        self.running.insert(task.step.clone(), s);
        Ok(agent)
    }

    fn poll(&mut self, ctx: &Ctx, rec: &StepRecord) -> AgentPoll {
        if !self.running.contains_key(&rec.step) {
            // A step an earlier engine started, whose process still runs (engine §8): follow it by its pid.
            let Some(agent) = rec.agent.clone().filter(|a| a.pid.is_some()) else {
                return AgentPoll::Ended(AgentEnd::failed("the step has no process to follow"));
            };
            let (spec, stall, deadline) = match spec_from_record(self, ctx, rec) {
                Ok(x) => x,
                Err(e) => return AgentPoll::Ended(AgentEnd::failed(format!("cannot follow the step: {}", e.message))),
            };
            let mut s = Session::new(spec, deadline, stall);
            s.follow(agent.pid.unwrap_or_default(), agent.pid_started);
            self.running.insert(rec.step.clone(), s);
        }
        let Some(s) = self.running.get_mut(&rec.step) else {
            return AgentPoll::Running;
        };
        let run = match s.early.take() {
            Some(run) => run,
            None => match s.rx.try_recv() {
                Ok(run) => run,
                Err(mpsc::TryRecvError::Empty) => return AgentPoll::Running,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Run::Failed("the step's thread ended without saying how the run ended".into())
                }
            },
        };
        match self.on_run(ctx, rec, run) {
            Next::Running => AgentPoll::Running,
            Next::Relaunched(agent) => AgentPoll::Relaunched(agent),
            Next::Ended(end) => {
                self.running.remove(&rec.step);
                AgentPoll::Ended(end)
            }
        }
    }

    fn cancel(&mut self, rec: &StepRecord) {
        if let Some(mut s) = self.running.remove(&rec.step) {
            s.stop();
            return;
        }
        // A process an earlier engine started.
        if let Some(a) = &rec.agent
            && let Some(pid) = a.pid
            && process_matches(Some(pid), a.pid_started)
        {
            headless::kill_tree(pid);
        }
    }

    fn resume(&mut self, ctx: &Ctx, rec: &StepRecord) -> Result<StepAgent, CasterError> {
        if let Some(mut old) = self.running.remove(&rec.step) {
            old.stop();
        }
        let (spec, stall, deadline) = spec_from_record(self, ctx, rec)?;
        if spec.session_id.trim().is_empty() {
            return Err(CasterError::new(ErrorCode::Usage, "the step has no session to resume"));
        }
        let base = rec.agent.clone().unwrap_or_default();
        let mut s = Session::new(spec.clone(), deadline, stall);
        // A session that ended with its result while no engine ran is applied, not run again.
        if let Some(r) = headless::final_result(&spec.jsonl) {
            s.early = Some(Run::Finished(Box::new(r)));
            let mut agent = base;
            agent.pid = None;
            agent.pid_started = None;
            self.running.insert(rec.step.clone(), s);
            return Ok(agent);
        }
        s.launch(spec.resumed(CONTINUE, true));
        match s.wait_pid() {
            Ok(pid) => {
                self.running.insert(rec.step.clone(), s);
                Ok(Self::agent_of(&base, pid))
            }
            Err(run) => Err(CasterError::new(
                ErrorCode::ProviderUnavailable,
                format!(
                    "claude did not resume: {}",
                    match run {
                        Run::Failed(m) => m,
                        other => format!("{other:?}"),
                    }
                ),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_session_ids_are_uuid_v4() {
        let a = session_uuid().unwrap();
        let b = session_uuid().unwrap();
        assert_ne!(a, b);
        let parts: Vec<&str> = a.split('-').collect();
        assert_eq!(
            parts.iter().map(|p| p.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12],
            "{a}"
        );
        assert!(parts[2].starts_with('4'), "{a}");
        assert!("89ab".contains(&parts[3][..1]), "{a}");
        assert!(a.chars().all(|c| c == '-' || c.is_ascii_hexdigit()));
    }

    #[test]
    fn claude_roles_outside_a_worktree_get_no_write_tools() {
        let lane = role_tools(Role::Lane).unwrap();
        assert!(lane.iter().any(|t| t == "Write") && lane.iter().any(|t| t == "Edit"));
        assert_eq!(role_tools(Role::BriefWriter).unwrap(), ["Read", "Grep", "Glob", "Bash"]);
        assert_eq!(role_tools(Role::Reviewer).unwrap(), ["Read", "Grep", "Glob", "Bash"]);
        assert_eq!(role_tools(Role::Owner).unwrap_err().code, ErrorCode::Usage);
    }

    #[test]
    fn claude_schemas_are_json_objects() {
        let review: Value = serde_json::from_str(&schema_of(StepKind::Review).unwrap()).unwrap();
        assert_eq!(review["title"], "Review");
        let brief: Value = serde_json::from_str(&schema_of(StepKind::Brief).unwrap()).unwrap();
        assert_eq!(brief["required"], json!(["brief"]));
        assert!(schema_of(StepKind::Build).is_none());
    }
}
