//! Agent steps behind a trait (docs/design/engine.md §3.2): the engine decides when a step starts, records it and
//! follows it; an [`Agents`] implementation runs the model. [`crate::claude::ClaudeAgents`] (E1c) implements it
//! with `caster_claude::headless`: one `claude -p` session per step, cancelled through its `StepControl`.
//! [`NoAgents`] runs none, and the scripted fake of [`crate::scripted`] serves the tests.

use caster_contracts::engine::{StepAgent, StepCost, StepKind, StepRecord};
use caster_contracts::ledger::Role;
use caster_contracts::state::NextAction;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::Ctx;
use std::path::PathBuf;

/// What one agent step is asked to do.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct AgentTask {
    /// The step ID (`<date>-<seq>-<kind>-<slice>`).
    pub step: String,
    pub kind: StepKind,
    pub slice: Option<String>,
    pub role: Role,
    /// The model the step runs on: its specialist's `models.<role>` when the trusted config names one, else
    /// `roles.<role>.model` (specialists §3.5).
    pub model: String,
    /// The lane's worktree for a build, a review, a decide or a fix, else the main checkout.
    pub cwd: PathBuf,
    /// Where the step streams: `@ops/engine/steps/<step>.jsonl`.
    pub stream: PathBuf,
    pub attempt: u32,
    /// The `next` action the step serves, with its `do` payload.
    pub action: NextAction,
    /// What the engine adds to the step's prompt: for a fix step after a conflicting merge, the merge's error (E3).
    pub note: String,
    /// For a fix step after a merge refused for what its lane can fix (`RATCHET`, `CHARTER_SCOPE`, the slice's own
    /// `EXAM_INVALID`, `FOREIGN_HANDOFF`), the refusal as the merge step recorded it (`<CODE>: <message>`), which the
    /// prompt lists as the first FIX item; none otherwise.
    pub finding: Option<String>,
    /// The specialist whose slice the step serves, from the trusted config (specialists §9.2); none for a step of
    /// no specialist.
    pub specialist: Option<String>,
    /// For a plan step in intake mode, the owner request (`R<n>`) it takes in, as its record names it (specialists
    /// §5.1); none for the plan of a milestone and for every other kind.
    pub request: Option<String>,
    /// The Claude Code version the engine read for a specialist's step ([`Agents::claude_version`]), which its
    /// contract's nonce is derived from (specialists §9.2); none when it is not known, or for a step of no
    /// specialist.
    pub claude_version: Option<String>,
    /// The engine asks the step to echo its contract's nonce as the first line of its final message (specialists
    /// §9.2): a specialist's step on a Claude Code version its contract was not confirmed on, or on an unknown one.
    pub ask_echo: bool,
    /// The engine found that this step of a specialist runs on caster's plain contract, with no specialist block and
    /// no nonce ([`crate::contract::takes_block`]): a control, or the Head while it runs as in 0.2 (specialists §4).
    /// `false` by default, so a specialist's step gets its block (or does not start) unless the engine said so.
    pub plain: bool,
    /// For a review step of a slice with a receipt, the read-only copy of its evidence the engine staged
    /// ([`crate::evidence`], specialists §7.4); none otherwise.
    pub evidence: Option<PathBuf>,
}

/// How a running agent step is doing.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AgentPoll {
    Running,
    /// Still running: the engine records this agent, so a restart checks the right pid. It is a new process of
    /// the same session (a resume after a stall, or an output sent back), or the pid of a run that was not known
    /// yet when the run was launched.
    Relaunched(StepAgent),
    /// The run ended its turn waiting on the owner's answers (engine §7): the step keeps its session, and the engine
    /// resumes it with [`Agents::resume_with`] once its questions are answered or released.
    Waiting(AgentWait),
    /// A usage limit cut the run (engine §4.4, E3): the step keeps its session, and the engine resumes it with
    /// [`Agents::resume_cut`] after the reset. The cut counts neither as a stall nor as a refusal.
    Limited(AgentLimit),
    Ended(AgentEnd),
}

/// A run that a usage limit cut (E3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AgentLimit {
    /// What the run said, in one line, its secrets redacted.
    pub said: String,
    /// The reset the text names, when it names one (`… limit reached|<unix seconds>`).
    pub reset: Option<chrono::DateTime<chrono::Utc>>,
    /// The session to resume, when the run reported one.
    pub session_id: Option<String>,
    /// An error result reported the hit: the run's `result`, or a `type=result` line of its stream, with `is_error`
    /// set. Only such a hit may take a full quota window's reset when its own text names none that one corroborates
    /// ([`crate::limit_reset`]).
    pub from_error: bool,
}

impl AgentLimit {
    pub fn new(said: impl Into<String>) -> Self {
        Self {
            said: said.into(),
            ..Self::default()
        }
    }
}

/// A run that ended waiting on the owner: its final message's last line was `Status: waiting on Q<n>[, Q<m>]`,
/// naming only questions this step asked (engine §7).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AgentWait {
    /// The questions it waits on, by number.
    pub questions: Vec<u32>,
    /// The session to resume, when the run reported one.
    pub session_id: Option<String>,
}

impl AgentWait {
    pub fn on(questions: Vec<u32>) -> Self {
        Self {
            questions,
            session_id: None,
        }
    }
}

/// How an agent step ended. The implementation has applied the step's output through ops before it reports the
/// end (E1c: the lane report, the review record, the brief), so the engine only records it.
///
/// A step the engine asked to echo its contract's nonce ([`AgentTask::ask_echo`], its agent's `echo` set to
/// `asked`) is checked on its first run that ends with a final message: the implementation sets the agent's
/// `echo` (on the record [`Agents::poll`] takes) to `echoed`, with the nonce's line taken out of the output it
/// applies, or to `missing`, and then ends the step failed without applying its output.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct AgentEnd {
    pub ok: bool,
    /// What the step did, in 10 lines or fewer.
    pub result: String,
    pub error: Option<String>,
    pub cost: Option<StepCost>,
    /// The session, when the implementation learnt it only at the end.
    pub session_id: Option<String>,
}

impl AgentEnd {
    pub fn done(result: impl Into<String>) -> Self {
        Self {
            ok: true,
            result: result.into(),
            ..Self::default()
        }
    }

    pub fn failed(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(error.into()),
            ..Self::default()
        }
    }
}

/// The agent side of the engine: start, poll, cancel and resume one step at a time. Calls come from the engine's
/// single loop thread; an implementation keeps its own threads (one per running session, for E1c).
///
/// A step can outlive the engine process that started it: after a restart the engine calls [`Agents::alive`] on
/// each running step's recorded agent, then [`Agents::poll`] for the live ones (it follows them again) and
/// [`Agents::resume`] once for the dead ones (docs/design/engine.md §8). `poll` therefore works from the step
/// record (its session, pid and stream), not only from what this process started.
///
/// `poll` and `cancel` take the record mutably: an implementation keeps the step's tallies there (its run time,
/// stalls, send-backs and cost), and the engine writes the record whenever a call changed it, so a restart
/// continues from them.
pub trait Agents: Send {
    /// Whether this implementation runs agent steps at all. When it does not, the engine starts none: it runs
    /// the mechanical steps only, and makes no lane worktree, since no lane would build in it.
    fn enabled(&self) -> bool {
        true
    }

    /// The version of the Claude Code the next step would run on (specialists §9.2, the contract nonce); `None`
    /// when it is not known, and for an implementation that runs no Claude Code.
    fn claude_version(&mut self, _ctx: &Ctx) -> Option<String> {
        None
    }

    /// Starts the step and returns its agent (role, model, session, pid, cwd).
    fn start(&mut self, ctx: &Ctx, task: &AgentTask) -> Result<StepAgent, CasterError>;

    /// How the step is doing; [`AgentPoll::Ended`] once, after which the engine stops polling it.
    fn poll(&mut self, ctx: &Ctx, step: &mut StepRecord) -> AgentPoll;

    /// Kills the step's process tree. The step stays resumable: its session is kept.
    fn cancel(&mut self, step: &mut StepRecord);

    /// Resumes a stopped or lost step in its session (`claude -p --resume`) and returns its new agent.
    fn resume(&mut self, ctx: &Ctx, step: &StepRecord) -> Result<StepAgent, CasterError>;

    /// Resumes a step that waited on the owner, in its session, with `message` (the owner's answers) on stdin, and
    /// returns its new agent (engine §7). Unlike [`Agents::resume`], it never applies the session's last result: that
    /// result is the waiting turn. An implementation that runs no agents refuses.
    fn resume_with(&mut self, _ctx: &Ctx, _step: &StepRecord, _message: &str) -> Result<StepAgent, CasterError> {
        Err(CasterError::new(
            ErrorCode::ProviderUnavailable,
            "this caster cannot resume a step with the owner's answers",
        ))
    }

    /// Resumes a step a usage limit cut, in its session, once the limit's reset is past (E3): its turn was cut, so
    /// it continues where it stopped. Like [`Agents::resume_with`], it never applies the session's last result (the
    /// limit's), and it counts no stall, refusal or recovery. An implementation that runs no agents refuses.
    fn resume_cut(&mut self, _ctx: &Ctx, _step: &StepRecord) -> Result<StepAgent, CasterError> {
        Err(CasterError::new(
            ErrorCode::ProviderUnavailable,
            "this caster cannot resume a step a usage limit cut",
        ))
    }

    /// Whether the step's recorded process is still alive: its pid runs and started when it was recorded.
    fn alive(&self, agent: &StepAgent) -> bool {
        process_matches(agent.pid, agent.pid_started)
    }
}

/// The agents of a caster that runs none: every start is refused and [`Agents::enabled`] is false.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoAgents;

impl NoAgents {
    fn refused() -> CasterError {
        CasterError::new(
            ErrorCode::ProviderUnavailable,
            "this caster runs no agent steps yet: the engine runs the mechanical steps only",
        )
    }
}

impl Agents for NoAgents {
    fn enabled(&self) -> bool {
        false
    }

    fn start(&mut self, _ctx: &Ctx, _task: &AgentTask) -> Result<StepAgent, CasterError> {
        Err(Self::refused())
    }

    fn poll(&mut self, _ctx: &Ctx, _step: &mut StepRecord) -> AgentPoll {
        AgentPoll::Ended(AgentEnd::failed(Self::refused().message))
    }

    fn cancel(&mut self, _step: &mut StepRecord) {}

    fn resume(&mut self, _ctx: &Ctx, _step: &StepRecord) -> Result<StepAgent, CasterError> {
        Err(Self::refused())
    }
}

/// When a process started, in Unix seconds; `None` when it does not run (or is a zombie).
pub fn process_started(pid: u32) -> Option<u64> {
    caster_claude::headless::process_started(pid)
}

/// Whether `pid` runs and started at `started` (within 2 s). A pid whose start time is unknown never matches: it
/// may be another process's by now, so the engine neither follows nor kills it, and takes the step as dead
/// (engine §8).
pub fn process_matches(pid: Option<u32>, started: Option<u64>) -> bool {
    match (pid, started) {
        (Some(pid), Some(started)) => {
            caster_claude::headless::ProcessWatch::new(pid, started).is_some_and(|mut w| w.alive())
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_process_check_knows_this_process_and_refuses_a_wrong_start_time() {
        let me = std::process::id();
        let started = process_started(me).expect("this process runs");
        assert!(process_matches(Some(me), Some(started)));
        assert!(
            !process_matches(Some(me), None),
            "a pid without its start time never matches"
        );
        assert!(!process_matches(Some(me), Some(started + 3600)), "a reused pid");
        assert!(!process_matches(None, None));
        assert!(!process_matches(Some(0), None));
    }
}
