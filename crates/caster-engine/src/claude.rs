//! [`ClaudeAgents`]: the agent steps brief, build and review as `claude -p` sessions (docs/design/engine.md §3.3).
//!
//! **A start** prepares the step through ops (`lane plan` for a build, `review packet` for a review, `brief new`
//! and the plan entry for a brief), writes the step's contract to `@ops/engine/contracts/<kind>.md`, picks the
//! session's UUID, writes the run's one-time step token (§5: `caster_hooks::files::write_step_token`, bound to
//! that session), and spawns `caster_claude::headless::spawn` on a thread of its own. Every resume of the session
//! gets a fresh token too, bound to the session it resumes. The run's thread waits for the process (at most
//! 20 s), and kills its process tree on a stop or a stall (no stream line for `lane.stall_min`); the role's
//! `timeout_min` counts the step's run time only (`ran_ms` on the step record). The engine's thread never waits
//! more than [`SPAWN_WAIT`] for a run's pid: a pid that comes later reaches the record at a later poll.
//!
//! **An end** is applied through ops on the engine's thread: `lane report` with a build's final message, `review
//! record` with a review's structured output (its `id` and `sha` checked against the review packet, its
//! `reviewer` set by the engine), and for a brief, the text written to its working copy, `brief lint`, then
//! `brief commit`. An output that an op refuses goes back to the session once per step by `--resume`, with the
//! reason; so do a brief's lint findings, once. A stall is resumed once with "Continue where you stopped." and
//! `CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1`. A result with `is_error`, a `subtype` other than `success`, a second
//! stall, a second refusal or the timeout fail the step. Every run's `total_cost_usd` and `usage` add up to the
//! step's cost. These tallies live on the step record, so a restart continues from them. Model text quoted into
//! an error or a result goes through the secret redaction first.
//!
//! **After a restart** a step whose process still runs is followed by its pid and recorded start time: a thread
//! checks the process once a second (killing it on a stall, the timeout or a stop), then reads the `result` line
//! of the step's JSONL, which the process writes itself ([`headless::final_result`]). A pid without its start
//! time is never followed nor killed. A lost step whose JSONL already ends with its result is applied rather than
//! resumed; a resume first marks the JSONL ([`headless::mark_resume`]), so no earlier run's result is applied
//! twice.
//!
//! **Questions** (engine §7). Every role may ask the owner through MCP `ask_add` ([`ASK_TOOL`]), which records the
//! asking step from the session's registration. A run whose final message ends with the line `Status: waiting on
//! Q<n>[, Q<m>]` ([`waiting_on`]), naming only questions this step asked, is not applied: the step waits on the owner
//! ([`AgentPoll::Waiting`]) and keeps its session. [`Agents::resume_with`] resumes it later with the owner's answers
//! in one message on stdin, through the same resume path (a fresh step token, the JSONL marked first).

use crate::agents::{AgentEnd, AgentPoll, AgentTask, AgentWait, Agents, process_matches};
use crate::engine::role_model;
use caster_claude::headless::{self, ProcessWatch, StepControl, StepOutcome, StepResult, StepSpec};
use caster_contracts::config::{ClaudeAuth, RoleModel};
use caster_contracts::engine::{StepAgent, StepCost, StepKind, StepRecord};
use caster_contracts::ledger::Role;
use caster_contracts::{CasterError, ErrorCode};
use caster_hooks::files::StepToken;
use caster_op::{Ctx, ProjectHandle};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The message that resumes a step after a stall, a lost process or a stop (engine §4.4).
pub const CONTINUE: &str = "Continue where you stopped.";

/// MCP `ask_add`, which every engine step's role may call to ask the owner (engine §7); the PreToolUse hook lets an
/// agent role call it only from an engine step's registered session.
pub const ASK_TOOL: &str = "mcp__plugin_caster_team__ask_add";
/// The caster MCP tools every engine step's role gets: [`ASK_TOOL`].
const STEP_MCP_TOOLS: &[&str] = &[ASK_TOOL];
/// The brief-writer's tools: it reads in the main checkout, and the engine runs its lint and its commit.
const BRIEF_WRITER_TOOLS: &[&str] = &["Read", "Grep", "Glob"];
/// The reviewer's tools: it reads, with a shell the hooks confine to the reviewers' allowlist (R-REV-01).
const REVIEWER_TOOLS: &[&str] = &["Read", "Grep", "Glob", "Bash"];
/// The caster MCP read tools a reviewer gets: none, as architecture §9 gives reviewers no caster MCP read tool. It
/// may still ask the owner ([`STEP_MCP_TOOLS`]).
const REVIEWER_MCP_TOOLS: &[&str] = &[];

/// The start of the line a final message ends with when the step cannot go on without the owner (engine §7).
pub const WAITING_LINE: &str = "Status: waiting on ";

/// How long a run's thread waits for its process before it gives the run up.
const PID_WAIT: Duration = Duration::from_secs(20);
/// The longest the engine's thread waits for a run's pid at its spawn.
pub const SPAWN_WAIT: Duration = Duration::from_secs(1);
/// How often a run's thread looks at a stop, and at its process's stream.
const WATCH: Duration = Duration::from_millis(50);
/// How often a followed process is looked up in the process table.
const PROC_CHECK: Duration = Duration::from_secs(1);
/// How long a cancel waits for the killed run's thread.
const CANCEL_WAIT: Duration = Duration::from_secs(20);
/// How often a running step's run time is written to its record.
const CHECKPOINT: Duration = Duration::from_secs(30);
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

/// The `--allowedTools` of an engine step's role, an allowlist per role (engine §3.3): the brief-writer reads
/// (Read, Grep, Glob); the reviewer reads with a shell the hooks confine (Read, Grep, Glob, Bash), plus its caster
/// MCP read tools, which are none; the lane gets the `tools:` of its plugin agent, as it writes in its worktree.
/// Every role also gets MCP `ask_add` (engine §7). No other role runs an engine step.
///
/// The list also keeps every MCP server but caster's out of a `-p` session: under `--permission-mode dontAsk` a
/// tool outside `--allowedTools` is refused without a prompt, while the PreToolUse hook passes an MCP tool that is
/// not caster's for every role (it gates only caster's own, by `McpMeta.roles`).
pub fn role_tools(role: Role) -> Result<Vec<String>, CasterError> {
    let listed =
        |tools: &[&[&str]]| -> Vec<String> { tools.iter().flat_map(|t| t.iter()).map(|t| (*t).to_string()).collect() };
    match role {
        Role::BriefWriter => Ok(listed(&[BRIEF_WRITER_TOOLS, STEP_MCP_TOOLS])),
        Role::Reviewer => Ok(listed(&[REVIEWER_TOOLS, REVIEWER_MCP_TOOLS, STEP_MCP_TOOLS])),
        Role::Lane => {
            let mut tools = caster_templates::agent_tools("lane")?;
            for t in STEP_MCP_TOOLS {
                if !tools.iter().any(|x| x == t) {
                    tools.push((*t).to_string());
                }
            }
            Ok(tools)
        }
        other => Err(CasterError::new(
            ErrorCode::Usage,
            format!("{} runs no engine step", other.as_str()),
        )),
    }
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

/// The `--json-schema` of a kind: `caster.review/1` for a review, its `sha` required (the engine compares it with
/// the commit it pinned at the step's start); `{brief}` for a brief; none for a build.
fn schema_of(kind: StepKind) -> Option<String> {
    match kind {
        StepKind::Review => caster_contracts::schema::schema(caster_contracts::review::REVIEW_CONTRACT).and_then(|s| {
            let mut s = serde_json::to_value(s).ok()?;
            let required = s.as_object_mut()?.entry("required").or_insert_with(|| json!([]));
            let list = required.as_array_mut()?;
            if !list.iter().any(|r| r == "sha") {
                list.push(json!("sha"));
            }
            serde_json::to_string(&s).ok()
        }),
        StepKind::Brief => Some(brief_schema().to_string()),
        _ => None,
    }
}

/// A text with its secrets redacted: model text goes through it before it reaches an error, a step record or
/// the ledger.
fn redact(text: &str) -> String {
    caster_formats::secrets::redact(text)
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

/// What the end of a run asks for: the step goes on in a new run of its session, it waits on the owner, or it ended.
enum Next {
    Relaunched(StepAgent),
    Waiting(AgentWait),
    Ended(AgentEnd),
}

/// The questions a final message waits on (engine §7): its last non-empty line is exactly `Status: waiting on
/// Q<n>[, Q<m>...]`, each number positive, written without leading zeros, and separated by commas. Anything else,
/// the line anywhere but last included, is `None`: a normal end.
pub fn waiting_on(text: &str) -> Option<Vec<u32>> {
    let last = text.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    let list = last.strip_prefix(WAITING_LINE)?;
    let mut out: Vec<u32> = Vec::new();
    for part in list.split(',') {
        let digits = part.trim().strip_prefix('Q')?;
        if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n: u32 = digits.parse().ok()?;
        if !out.contains(&n) {
            out.push(n);
        }
    }
    (!out.is_empty()).then_some(out)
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

/// What a step has used up: kept on its record ([`Tally::of`], [`Session::tally_into`]), so that "once" means
/// once per step, across restarts.
#[derive(Debug, Clone, Default)]
struct Tally {
    /// The run time of the step's ended runs.
    ran: Duration,
    stalls: u32,
    refused: u32,
    lint_rounds: u32,
    cost: Option<StepCost>,
}

impl Tally {
    fn of(rec: &StepRecord) -> Self {
        Self {
            ran: Duration::from_millis(rec.ran_ms),
            stalls: rec.stalls,
            refused: rec.refused,
            lint_rounds: rec.lint_rounds,
            cost: rec.cost.clone(),
        }
    }
}

/// A step's session in this process.
#[derive(Debug)]
struct Session {
    /// The spec of the step's first run; every resume derives from it.
    spec: StepSpec,
    slice: String,
    ops: PathBuf,
    control: StepControl,
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<Run>,
    /// A run's end, read while the engine's thread waited for its pid, or known without a run.
    early: Option<Run>,
    thread: Option<JoinHandle<()>>,
    /// The role's timeout, which the step's run time may not pass.
    timeout: Duration,
    stall: Duration,
    tally: Tally,
    /// When the current run began (or began to be followed); `None` between runs.
    run_start: Option<Instant>,
    /// The current run's step token, removed once the run's SessionStart is past, and when the run ends.
    token: Option<RunToken>,
    /// The pid the step's record holds.
    reported: Option<u32>,
    /// When the run time was last written to the record.
    checkpoint: Instant,
    /// A session this process rebuilt from the step's record (a step an earlier engine ran): its run's end may
    /// have come while no engine read it, so its waiting line counts even for questions answered since (engine §7).
    recovered: bool,
}

/// A run's step token, which the run's thread removes as soon as the run's session is registered (its hook
/// consumed it) or the run's first stream line comes: the SessionStart hook runs before that line, so a token still
/// there then was not consumed, and the session stays confined (engine §5).
#[derive(Debug, Clone)]
struct RunToken {
    path: PathBuf,
    ops: PathBuf,
    step: String,
    created: DateTime<Utc>,
}

impl RunToken {
    /// Removes the token when the run wrote a stream line, or (when `look`) when a step token registered the
    /// step's session since the token's creation; whether it did.
    fn settle(&self, control: &StepControl, look: bool) -> bool {
        let past =
            control.lines() > 0 || (look && caster_hooks::files::step_registered(&self.ops, &self.step, self.created));
        if past {
            let _ = std::fs::remove_file(&self.path);
        }
        past
    }

    fn remove(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Session {
    fn new(spec: StepSpec, slice: &str, ops: &Path, timeout: Duration, stall: Duration, tally: Tally) -> Self {
        let (_, rx) = mpsc::channel();
        Self {
            spec,
            slice: slice.to_string(),
            ops: ops.to_path_buf(),
            control: StepControl::new(),
            stop: Arc::new(AtomicBool::new(false)),
            rx,
            early: None,
            thread: None,
            timeout,
            stall,
            tally,
            run_start: None,
            token: None,
            reported: None,
            checkpoint: Instant::now(),
            recovered: false,
        }
    }

    /// The deadline of a run that begins now: the timeout less the run time spent.
    fn deadline(&self, now: Instant) -> Instant {
        now + self.timeout.saturating_sub(self.tally.ran)
    }

    /// Writes the one-time step token of the next run (engine §5): a start's names the session it starts, a
    /// resume's the session it resumes. Returns its nonce.
    fn write_token(&mut self, ctx: &Ctx, resume: bool) -> Result<String, CasterError> {
        let nonce = caster_adopt::try_nonce()?;
        let (step, role, worktree) = (self.spec.step.as_str(), self.spec.role, fwd(&self.spec.cwd));
        let session = self.spec.session_id.as_str();
        let created = ctx.now();
        let token = if resume {
            StepToken::for_resume(step, role, &self.slice, &worktree, session, created)
        } else {
            StepToken::for_start(step, role, &self.slice, &worktree, session, created)
        };
        let path = caster_hooks::files::write_step_token(&self.ops, &nonce, &token)?;
        self.token = Some(RunToken {
            path,
            ops: self.ops.clone(),
            step: step.to_string(),
            created,
        });
        Ok(nonce)
    }

    /// Spawns a run of `spec` (the first, or a resume) on a thread of its own.
    fn launch(&mut self, spec: StepSpec) {
        let (tx, rx) = mpsc::channel();
        let control = StepControl::new();
        let now = Instant::now();
        let (stop, stall, deadline) = (Arc::clone(&self.stop), self.stall, self.deadline(now));
        let watched = control.clone();
        let token = self.token.clone();
        self.thread = Some(std::thread::spawn(move || {
            let _ = tx.send(watch(spec, &watched, &stop, (stall, deadline), token));
        }));
        self.control = control;
        self.rx = rx;
        self.early = None;
        self.run_start = Some(now);
    }

    /// Follows a process an earlier engine started, by its pid and start time, until it ends. Its run clock
    /// starts now: the time no engine ran does not count.
    fn follow(&mut self, pid: u32, started: u64) {
        let (tx, rx) = mpsc::channel();
        let now = Instant::now();
        let (stop, stall, deadline) = (Arc::clone(&self.stop), self.stall, self.deadline(now));
        let jsonl = self.spec.jsonl.clone();
        self.thread = Some(std::thread::spawn(move || {
            let _ = tx.send(follow(pid, started, &jsonl, &stop, stall, deadline));
        }));
        self.rx = rx;
        self.early = None;
        self.run_start = Some(now);
        self.reported = Some(pid);
    }

    /// The pid of the run just launched, once known within `bound`; `None` when it is not known yet, or the run
    /// ended without one (then in `early`).
    fn wait_spawned(&mut self, bound: Duration) -> Option<u32> {
        let until = Instant::now() + bound;
        loop {
            if let Some(pid) = self.control.pid() {
                return Some(pid);
            }
            if self.early.is_some() {
                return None;
            }
            match self.rx.recv_timeout(Duration::from_millis(10)) {
                Ok(run) => self.early = Some(run),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.early = Some(Run::Failed("the step's thread ended without a word".into()));
                }
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= until => return None,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// The step's run time now: the ended runs' and the current run's.
    fn ran_now(&self) -> Duration {
        self.tally.ran + self.run_start.map_or(Duration::ZERO, |t| t.elapsed())
    }

    /// Closes the current run: its time joins the step's, its unused token goes, and its thread is joined.
    fn end_run(&mut self) {
        self.tally.ran = self.ran_now();
        self.run_start = None;
        if let Some(token) = self.token.take() {
            token.remove();
        }
        if let Some(t) = self.thread.take()
            && t.is_finished()
        {
            let _ = t.join();
        }
    }

    /// Writes the step's tallies to its record.
    fn tally_into(&self, rec: &mut StepRecord) {
        rec.ran_ms = u64::try_from(self.ran_now().as_millis()).unwrap_or(u64::MAX);
        rec.stalls = self.tally.stalls;
        rec.refused = self.tally.refused;
        rec.lint_rounds = self.tally.lint_rounds;
        if self.tally.cost.is_some() {
            rec.cost = self.tally.cost.clone();
        }
    }

    fn add_cost(&mut self, r: &StepResult) {
        let c = self.tally.cost.get_or_insert_with(StepCost::default);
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

/// Kills the tree of a run's process when its pid still names it (its start time matches).
fn kill_known(control: &StepControl) {
    if let (Some(pid), Some(started)) = (control.pid(), control.pid_started())
        && process_matches(Some(pid), Some(started))
    {
        headless::kill_tree(pid);
    }
}

/// One run, on its thread: `headless::spawn` on a thread of its own, watched for its pid, a stop and a stall,
/// and its step token removed once its SessionStart is past ([`RunToken::settle`]).
fn watch(
    mut spec: StepSpec,
    control: &StepControl,
    stop: &AtomicBool,
    (stall, deadline): (Duration, Instant),
    mut token: Option<RunToken>,
) -> Run {
    spec.timeout = deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(100));
    let (tx, rx) = mpsc::channel();
    let spawned = control.clone();
    std::thread::spawn(move || {
        let _ = tx.send(headless::spawn(&spec, &spawned));
    });
    let stall_ms = u64::try_from(stall.as_millis()).unwrap_or(u64::MAX);
    let pid_until = Instant::now() + PID_WAIT;
    let (mut stalled, mut stopped) = (false, false);
    let mut looked = Instant::now();
    let outcome = loop {
        match rx.recv_timeout(WATCH) {
            Ok(outcome) => break outcome,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                control.cancel();
                kill_known(control);
                return Run::Failed("the step's spawn ended without an outcome; its process tree was killed".into());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if let Some(t) = &token {
            let look = looked.elapsed() >= PROC_CHECK;
            if look {
                looked = Instant::now();
            }
            if t.settle(control, look) {
                token = None;
            }
        }
        if control.is_cancelled() {
            continue;
        }
        if stop.load(Ordering::SeqCst) {
            stopped = true;
            control.cancel();
        } else if control.pid().is_none() {
            if Instant::now() >= pid_until {
                // The spawn may still return: the cancel makes it kill what it started.
                control.cancel();
                return Run::Failed(format!("claude gave no process within {} s", PID_WAIT.as_secs()));
            }
        } else if unix_ms().saturating_sub(control.last_line_ms()) > stall_ms {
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

/// Kills a followed process's tree, if the watch still sees it, and waits a bounded time for it to go.
fn kill_followed(pid: u32, watch: &mut ProcessWatch, then: Run) -> Run {
    if watch.alive() {
        headless::kill_tree(pid);
        let until = Instant::now() + Duration::from_secs(10);
        while watch.alive() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    then
}

/// A process an earlier engine started, on its thread: looked up by pid and start time once a second (its JSONL
/// growing is its stream), killed on a stop, the timeout or a stall, then its result read from the JSONL.
fn follow(pid: u32, started: u64, jsonl: &Path, stop: &AtomicBool, stall: Duration, deadline: Instant) -> Run {
    let len = || std::fs::metadata(jsonl).map_or(0, |m| m.len());
    let mut watch = ProcessWatch::new(pid, started);
    let mut alive = watch.as_mut().is_some_and(ProcessWatch::alive);
    let (mut seen, mut moved, mut checked) = (len(), Instant::now(), Instant::now());
    while alive {
        if let Some(w) = watch.as_mut() {
            if stop.load(Ordering::SeqCst) {
                return kill_followed(pid, w, Run::Stopped);
            }
            if checked.elapsed() >= PROC_CHECK {
                checked = Instant::now();
                if Instant::now() >= deadline {
                    return kill_followed(pid, w, Run::TimedOut);
                }
                let now = len();
                if now != seen {
                    (seen, moved) = (now, Instant::now());
                } else if moved.elapsed() > stall {
                    return kill_followed(pid, w, Run::Stalled);
                }
                alive = w.alive();
            }
        }
        if alive {
            std::thread::sleep(WATCH);
        }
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

/// The first line of a text, at most [`QUOTE`] characters, its secrets redacted.
fn quote(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default().trim();
    let mut out: String = line.chars().take(QUOTE).collect();
    if line.chars().count() > QUOTE {
        out.push_str("...");
    }
    redact(&out)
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

/// What a step starts with: its prompt, and for a review the review packet's commit, which the step pins.
fn prompt_for(ctx: &Ctx, kind: StepKind, id: &str) -> Result<(String, Option<String>), CasterError> {
    match kind {
        StepKind::Build => Ok((
            op(ctx, "lane.plan", json!({"id": id}))?["prompt"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            None,
        )),
        StepKind::Review => {
            let packet = op(ctx, "review.packet", json!({"id": id}))?;
            let sha = packet["sha"].as_str().map(str::trim).unwrap_or_default().to_string();
            if sha.is_empty() {
                return Err(CasterError::new(
                    ErrorCode::Internal,
                    format!("the review packet of {id} names no commit"),
                ));
            }
            Ok((packet["prompt"].as_str().unwrap_or_default().to_string(), Some(sha)))
        }
        StepKind::Brief => {
            let file = brief_file(ctx, id)?;
            if !file.is_file() {
                op(ctx, "brief.new", json!({"id": id}))?;
            }
            let skeleton = std::fs::read_to_string(&file).map_err(|e| {
                CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", file.display(), e.kind()))
            })?;
            Ok((brief_prompt(id, &plan_entry(ctx, id), &skeleton), None))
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

impl ClaudeAgents {
    /// What every run of a role's step starts from: the engine's environment, the CLI, the role, its turn limit,
    /// the project's `[engine] claude_auth` and `cargo_jobs` (engine §4.2), and the role's tools.
    fn base_spec(&self, ctx: &Ctx, p: &ProjectHandle, role: Role, rm: &RoleModel) -> Result<StepSpec, CasterError> {
        let mut spec = StepSpec::from_env(&ctx.env);
        spec.cli = self.cli.clone();
        spec.role = role;
        spec.max_turns = rm.max_turns.max(1);
        spec.inherit_auth = p.config.engine.claude_auth == ClaudeAuth::Inherit;
        spec.cargo_jobs = p.config.engine.cargo_jobs.max(1);
        spec.allowed_tools = role_tools(role)?;
        Ok(spec)
    }

    /// The role's timeout and the project's stall time, or their test overrides.
    fn limits(&self, p: &ProjectHandle, rm: &RoleModel) -> (Duration, Duration) {
        (
            self.timeout.unwrap_or_else(|| minutes(rm.timeout_min)),
            self.stall.unwrap_or_else(|| minutes(p.config.lane.stall_min)),
        )
    }

    /// The session of a step this process did not start, rebuilt from its record, its tallies with it.
    fn session_from_record(&self, ctx: &Ctx, rec: &StepRecord) -> Result<Session, CasterError> {
        let p = ctx.project()?;
        let agent = rec.agent.clone().unwrap_or_default();
        let role = rec.kind.role().unwrap_or(agent.role);
        let rm = role_model(&p.config, role);
        let mut spec = self.base_spec(ctx, p, role, rm)?;
        spec.model = if agent.model.is_empty() {
            rm.model.clone()
        } else {
            agent.model.clone()
        };
        spec.session_id = agent.session_id.clone();
        spec.cwd = PathBuf::from(&agent.cwd);
        spec.json_schema = schema_of(rec.kind);
        spec.contract = Some(write_contract(&p.ops_dir, rec.kind)?);
        spec.jsonl = caster_state::engine::stream_path(&p.ops_dir, &rec.step);
        spec.step = rec.step.clone();
        let (timeout, stall) = self.limits(p, rm);
        let slice = rec.slice.clone().unwrap_or_default();
        let mut s = Session::new(spec, &slice, &p.ops_dir, timeout, stall, Tally::of(rec));
        s.recovered = true;
        Ok(s)
    }

    /// The agent of a run just launched: the record's (or the task's), with the run's pid and start time.
    fn agent_of(base: &StepAgent, pid: Option<u32>, started: Option<u64>) -> StepAgent {
        let mut a = base.clone();
        a.pid = pid;
        a.pid_started = pid.and(started);
        a
    }

    /// Launches a resume of the session with its fresh token, and returns the step's agent with its new process
    /// (without one when its pid is not known yet: a later poll records it).
    fn relaunch(ctx: &Ctx, s: &mut Session, base: &StepAgent, message: &str, interrupted: bool) -> Next {
        let mut spec = s.spec.resumed(message, interrupted);
        let marked = headless::mark_resume(&spec.jsonl);
        match marked.and_then(|()| s.write_token(ctx, true)) {
            Ok(nonce) => spec.step_token = nonce,
            Err(e) => {
                return Next::Ended(AgentEnd::failed(format!(
                    "the resume could not be prepared: {}",
                    e.message
                )));
            }
        }
        s.launch(spec);
        let mut base = base.clone();
        base.session_id = s.spec.session_id.clone();
        let pid = s.wait_spawned(SPAWN_WAIT);
        s.reported = pid;
        Next::Relaunched(Self::agent_of(&base, pid, s.control.pid_started()))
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

    /// A review's `id` must be the step's slice (filled in when empty), and its `sha` the review packet's commit
    /// the step pinned at its start (a 7-digit or longer prefix of it counts, and is written in full): an empty or
    /// another sha is sent back. The engine sets `reviewer`: the step's model.
    fn apply_review(ctx: &Ctx, rec: &StepRecord, id: &str, r: &StepResult) -> Result<String, Problem> {
        const AGAIN: &str = "Return the corrected caster.review/1 object as your structured output.";
        let Some(mut review) = r.structured_output.clone().filter(Value::is_object) else {
            return Err(Problem::Refused(format!(
                "Your session ended without a structured output object. {AGAIN}"
            )));
        };
        let text = |v: &Value, key: &str| v[key].as_str().map(str::trim).unwrap_or_default().to_string();
        let given_id = text(&review, "id");
        if given_id.is_empty() {
            review["id"] = json!(id);
        } else if given_id != id {
            return Err(Problem::Refused(format!(
                "Your review names slice {}, but this step reviews {id}. {AGAIN}",
                quote(&given_id)
            )));
        }
        let Some(packet_sha) = rec
            .agent
            .as_ref()
            .and_then(|a| a.review_sha.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            return Err(Problem::Fail(
                "the step pinned no review packet commit at its start: its review cannot be checked".into(),
            ));
        };
        let given_sha = text(&review, "sha").to_ascii_lowercase();
        if given_sha.is_empty() {
            return Err(Problem::Refused(format!(
                "Your review names no commit; the review packet's commit is {packet_sha}. {AGAIN}"
            )));
        }
        let same_commit = given_sha.len() >= 7
            && given_sha.chars().all(|c| c.is_ascii_hexdigit())
            && packet_sha.to_ascii_lowercase().starts_with(&given_sha);
        if !same_commit {
            return Err(Problem::Refused(format!(
                "Your review names commit {}, but the review packet's commit is {packet_sha}. {AGAIN}",
                quote(&given_sha)
            )));
        }
        review["sha"] = json!(packet_sha);
        let reviewer = rec.agent.as_ref().map(|a| a.model.clone()).unwrap_or_default();
        review["reviewer"] = json!(reviewer);
        let fail = |e: CasterError| Problem::Fail(format!("{}: {}", e.code.as_str(), e.message));
        let file = scratch(ctx, &rec.step, "review.json", &review.to_string()).map_err(fail)?;
        let out = op(ctx, "review.record", json!({"id": id, "file": file}))
            .map_err(|e| refused_or_fail("review record", e, AGAIN))?;
        let sha: String = out["sha"].as_str().unwrap_or_default().chars().take(7).collect();
        Ok(format!(
            "review {id}: {} at {sha}, {} finding(s)",
            quote(review["verdict"].as_str().unwrap_or("recorded")),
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

    /// The questions a finished run waits on: the final message's waiting line ([`waiting_on`]), when every
    /// number it names is a question of the questions file that this step asked (its `step`) and that is still
    /// open. `None` otherwise, and the run ends as usual: a step never waits on an answer it already has, so a
    /// waiting line cannot make the engine resume it again and again.
    ///
    /// A `recovered` run (its end read back from its stream by an engine that did not see it end) also waits on
    /// questions answered since: it did end waiting, and its answers resume it at once. So a waiting turn is never
    /// applied as an output, whatever happened between its end and the record.
    fn waits(ctx: &Ctx, rec: &StepRecord, r: &StepResult, recovered: bool) -> Option<Vec<u32>> {
        let wanted = waiting_on(&r.result)?;
        let listed = op(ctx, "ask.list", json!({})).ok()?;
        let asked: Vec<u64> = listed["questions"]
            .as_array()?
            .iter()
            .filter(|q| q["step"].as_str().map(str::trim) == Some(rec.step.as_str()))
            .filter(|q| recovered || q["answer"].as_str().is_none_or(|a| a.trim().is_empty()))
            .filter_map(|q| q["n"].as_u64())
            .collect();
        wanted.iter().all(|n| asked.contains(&u64::from(*n))).then_some(wanted)
    }

    /// What the end of a run asks for: an applied output, a resume, or a failure. The run is closed already.
    fn on_run(&mut self, ctx: &Ctx, rec: &StepRecord, run: Run) -> Next {
        let Some(s) = self.running.get_mut(&rec.step) else {
            return Next::Ended(AgentEnd::failed("the step's session is gone"));
        };
        let base = rec.agent.clone().unwrap_or_default();
        let ended = |s: &Session, mut end: AgentEnd, session: Option<&str>| {
            end.cost = s.tally.cost.clone();
            end.session_id = session.filter(|x| !x.is_empty()).map(str::to_string);
            end.result = redact(&end.result);
            end.error = end.error.map(|e| redact(&e));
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
                if let Some(questions) = Self::waits(ctx, rec, &r, s.recovered) {
                    let mut w = AgentWait::on(questions);
                    w.session_id = Some(r.session_id.clone()).filter(|x| !x.trim().is_empty());
                    return Next::Waiting(w);
                }
                match Self::apply(ctx, rec, &r) {
                    Ok(line) => ended(s, AgentEnd::done(line), Some(&r.session_id)),
                    Err(Problem::Refused(msg)) if s.tally.refused == 0 => {
                        s.tally.refused += 1;
                        Self::relaunch(ctx, s, &base, &msg, false)
                    }
                    Err(Problem::Lint(msg)) if s.tally.lint_rounds == 0 => {
                        s.tally.lint_rounds += 1;
                        Self::relaunch(ctx, s, &base, &msg, false)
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
            Run::Stalled if s.tally.stalls == 0 => {
                s.tally.stalls += 1;
                Self::relaunch(ctx, s, &base, CONTINUE, true)
            }
            Run::Stalled => {
                s.tally.stalls += 1;
                ended(
                    s,
                    AgentEnd::failed(format!(
                        "stalled twice: no stream line for {} s, again after its one resume",
                        s.stall.as_secs()
                    )),
                    None,
                )
            }
            Run::TimedOut => ended(
                s,
                AgentEnd::failed("timed out: past roles.<role>.timeout_min of run time; its process tree was killed"),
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
        let mut spec = self.base_spec(ctx, &p, role, &rm)?;
        spec.model = task.model.clone();
        spec.cwd = task.cwd.clone();
        spec.json_schema = schema_of(task.kind);
        let (prompt, review_sha) = prompt_for(ctx, task.kind, &slice)?;
        spec.prompt = prompt;
        spec.contract = Some(write_contract(&p.ops_dir, task.kind)?);
        spec.jsonl = task.stream.clone();
        spec.step = task.step.clone();
        spec.session_id = session_uuid()?;
        let (timeout, stall) = self.limits(&p, &rm);
        let mut s = Session::new(spec.clone(), &slice, &p.ops_dir, timeout, stall, Tally::default());
        spec.step_token = s.write_token(ctx, false)?;
        s.launch(spec.clone());
        let pid = s.wait_spawned(SPAWN_WAIT);
        if pid.is_none()
            && let Some(run) = s.early.take()
        {
            s.end_run();
            let why = match run {
                Run::Failed(m) => redact(&m),
                _ => "its run ended before its process was known".to_string(),
            };
            return Err(CasterError::new(
                ErrorCode::ProviderUnavailable,
                format!("claude did not start: {why}"),
            ));
        }
        let mut agent = StepAgent::default();
        agent.role = role;
        agent.model = task.model.clone();
        agent.session_id = spec.session_id.clone();
        agent.cwd = fwd(&task.cwd);
        agent.review_sha = review_sha;
        s.reported = pid;
        let agent = Self::agent_of(&agent, pid, s.control.pid_started());
        self.running.insert(task.step.clone(), s);
        Ok(agent)
    }

    fn poll(&mut self, ctx: &Ctx, rec: &mut StepRecord) -> AgentPoll {
        if !self.running.contains_key(&rec.step) {
            // A step an earlier engine started, whose process still runs (engine §8): follow it by its pid and
            // start time. Without its start time the pid may be another process's: the step is taken as ended.
            let mut s = match self.session_from_record(ctx, rec) {
                Ok(s) => s,
                Err(e) => {
                    return AgentPoll::Ended(AgentEnd::failed(format!("cannot follow the step: {}", e.message)));
                }
            };
            match rec.agent.as_ref().and_then(|a| a.pid.zip(a.pid_started)) {
                Some((pid, started)) => s.follow(pid, started),
                None => {
                    s.early = Some(match headless::final_result(&s.spec.jsonl) {
                        Some(r) => Run::Finished(Box::new(r)),
                        None => Run::Failed(
                            "the step's process has no recorded start time to follow it by, and its stream has no \
                             result"
                                .into(),
                        ),
                    });
                }
            }
            self.running.insert(rec.step.clone(), s);
        }
        let Some(s) = self.running.get_mut(&rec.step) else {
            return AgentPoll::Running;
        };
        if s.early.is_none() {
            match s.rx.try_recv() {
                Ok(run) => s.early = Some(run),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    s.early = Some(Run::Failed(
                        "the step's thread ended without saying how the run ended".into(),
                    ));
                }
            }
        }
        if let Some(run) = s.early.take() {
            s.end_run();
            let next = self.on_run(ctx, rec, run);
            if let Some(s) = self.running.get(&rec.step) {
                s.tally_into(rec);
            }
            return match next {
                Next::Relaunched(agent) => AgentPoll::Relaunched(agent),
                // The run is over; the session stays on the record, for the resume with the answers.
                Next::Waiting(wait) => {
                    self.running.remove(&rec.step);
                    AgentPoll::Waiting(wait)
                }
                Next::Ended(end) => {
                    self.running.remove(&rec.step);
                    AgentPoll::Ended(end)
                }
            };
        }
        if s.checkpoint.elapsed() >= CHECKPOINT {
            s.checkpoint = Instant::now();
            s.tally_into(rec);
        }
        // A run's pid that came after its launch: the record learns it now.
        if let Some(pid) = s.control.pid()
            && s.reported != Some(pid)
        {
            s.reported = Some(pid);
            let mut base = rec.agent.clone().unwrap_or_default();
            base.session_id = s.spec.session_id.clone();
            return AgentPoll::Relaunched(Self::agent_of(&base, Some(pid), s.control.pid_started()));
        }
        AgentPoll::Running
    }

    fn cancel(&mut self, rec: &mut StepRecord) {
        if let Some(mut s) = self.running.remove(&rec.step) {
            s.stop();
            s.end_run();
            s.tally_into(rec);
            return;
        }
        // A process an earlier engine started: killed only when its pid still names it.
        if let Some(a) = &rec.agent
            && process_matches(a.pid, a.pid_started)
            && let Some(pid) = a.pid
        {
            headless::kill_tree(pid);
        }
    }

    fn resume(&mut self, ctx: &Ctx, rec: &StepRecord) -> Result<StepAgent, CasterError> {
        if let Some(mut old) = self.running.remove(&rec.step) {
            old.stop();
            old.end_run();
        }
        let mut s = self.session_from_record(ctx, rec)?;
        if s.spec.session_id.trim().is_empty() {
            return Err(CasterError::new(ErrorCode::Usage, "the step has no session to resume"));
        }
        let mut agent = rec.agent.clone().unwrap_or_default();
        // A session that ended with its result while no engine ran is applied (or waits), not run again.
        if let Some(r) = headless::final_result(&s.spec.jsonl) {
            s.early = Some(Run::Finished(Box::new(r)));
            agent.pid = None;
            agent.pid_started = None;
            self.running.insert(rec.step.clone(), s);
            return Ok(agent);
        }
        self.launch_resume(ctx, rec, s, CONTINUE, true)
    }

    fn resume_with(&mut self, ctx: &Ctx, rec: &StepRecord, message: &str) -> Result<StepAgent, CasterError> {
        if let Some(mut old) = self.running.remove(&rec.step) {
            old.stop();
            old.end_run();
        }
        let s = self.session_from_record(ctx, rec)?;
        if s.spec.session_id.trim().is_empty() {
            return Err(CasterError::new(ErrorCode::Usage, "the step has no session to resume"));
        }
        if !s.spec.cwd.is_dir() {
            return Err(CasterError::new(
                ErrorCode::NotFound,
                format!("the step's working directory {} is gone", fwd(&s.spec.cwd)),
            ));
        }
        self.launch_resume(ctx, rec, s, message, false)
    }
}

impl ClaudeAgents {
    /// Launches a resume of a step's session with `message` on stdin: the JSONL marked first, a fresh step token
    /// bound to the session it resumes, then the run; the step's agent with its new process.
    fn launch_resume(
        &mut self,
        ctx: &Ctx,
        rec: &StepRecord,
        mut s: Session,
        message: &str,
        interrupted: bool,
    ) -> Result<StepAgent, CasterError> {
        let agent = rec.agent.clone().unwrap_or_default();
        let mut spec = s.spec.resumed(message, interrupted);
        headless::mark_resume(&spec.jsonl)?;
        spec.step_token = s.write_token(ctx, true)?;
        s.launch(spec);
        let pid = s.wait_spawned(SPAWN_WAIT);
        if pid.is_none()
            && let Some(Run::Failed(m)) = &s.early
        {
            let why = redact(m);
            s.end_run();
            return Err(CasterError::new(
                ErrorCode::ProviderUnavailable,
                format!("claude did not resume: {why}"),
            ));
        }
        s.reported = pid;
        // This process launched the run, so it sees the run end.
        s.recovered = false;
        let agent = Self::agent_of(&agent, pid, s.control.pid_started());
        self.running.insert(rec.step.clone(), s);
        Ok(agent)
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

    /// Engine §3.3: each role's tools are an allowlist, pinned here.
    #[test]
    fn claude_role_tools_are_an_allowlist_per_role() {
        let ask = "mcp__plugin_caster_team__ask_add";
        assert_eq!(
            role_tools(Role::BriefWriter).unwrap(),
            ["Read", "Grep", "Glob", ask],
            "the brief-writer reads only, and may ask: the engine lints and commits"
        );
        assert_eq!(
            role_tools(Role::Reviewer).unwrap(),
            ["Read", "Grep", "Glob", "Bash", ask],
            "the reviewer reads, with a confined shell, gets no caster MCP read tool, and may ask"
        );
        let mcp = |t: &str| format!("mcp__plugin_caster_team__{t}");
        let mut lane: Vec<String> = ["Bash", "Read", "Edit", "Write", "Grep", "Glob", "WebFetch", "WebSearch"]
            .iter()
            .map(|t| (*t).to_string())
            .collect();
        lane.extend(["status", "slice", "slices", "brief_lint", "gate_last", "ask_add"].map(mcp));
        assert_eq!(role_tools(Role::Lane).unwrap(), lane, "the lane plugin agent's tools");
        for other in [
            Role::Owner,
            Role::Orchestrator,
            Role::Interactive,
            Role::Fixer,
            Role::Merger,
            Role::Scribe,
            Role::Digest,
            Role::Subagent,
        ] {
            assert_eq!(role_tools(other).unwrap_err().code, ErrorCode::Usage, "{other:?}");
        }
    }

    /// Engine §7: the waiting line is read strictly, from the final message's last line only.
    #[test]
    fn claude_waiting_line_is_strict_and_last() {
        assert_eq!(waiting_on("I need the owner.\nStatus: waiting on Q3"), Some(vec![3]));
        assert_eq!(waiting_on("Status: waiting on Q3, Q12\n\n"), Some(vec![3, 12]));
        assert_eq!(
            waiting_on("Status: waiting on Q3,Q4, Q3"),
            Some(vec![3, 4]),
            "repeats once"
        );
        for not in [
            "",
            "Done.",
            "Status: waiting on Q3\nThen I stopped.",
            "status: waiting on Q3",
            "Status: waiting on 3",
            "Status: waiting on Q",
            "Status: waiting on Q0",
            "Status: waiting on Q03",
            "Status: waiting on Q3, ",
            "Status: waiting on Q3 and Q4",
            "Status: waiting on Q3.",
            "**Status: waiting on Q3**",
            "Status: waiting on Q99999999999",
        ] {
            assert_eq!(waiting_on(not), None, "{not:?}");
        }
    }

    #[test]
    fn claude_schemas_are_json_objects() {
        let review: Value = serde_json::from_str(&schema_of(StepKind::Review).unwrap()).unwrap();
        assert_eq!(review["title"], "Review");
        assert_eq!(review["required"], json!(["sha"]), "the review names its commit");
        let brief: Value = serde_json::from_str(&schema_of(StepKind::Brief).unwrap()).unwrap();
        assert_eq!(brief["required"], json!(["brief"]));
        assert!(schema_of(StepKind::Build).is_none());
    }

    #[test]
    fn claude_quotes_redact_secrets() {
        // Built at run time, so the source holds no token-shaped literal.
        let token = format!("{}_{}", "ghp", "0123456789abcdefghijklmnopqrstuvwxyzAB");
        let said = quote(&format!("Done. My key is {token}, use it."));
        assert!(!said.contains(&token), "{said}");
        assert!(said.starts_with("Done. My key is [redacted: "), "{said}");
    }
}
