//! The snapshot the collector builds and the UI draws. Plain data, no I/O.
//!
//! The project state (stages, flags, runs, questions, quota readings) comes from caster-state's
//! `caster.status/1`; the session, its feed and its subagents from caster-claude; commit subjects from
//! caster-io's git reader. This module only shapes them for the views.

use caster_contracts::state::{Flag, StatusSnapshot};
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;

pub use caster_claude::orchestrator::{FeedItem, FeedKind as Feed};
pub use caster_claude::sessions::Job;
pub use caster_claude::subagents::{Agent, AgentStatus};
pub use caster_contracts::economy::{QuotaPoint, Usage, Window};
pub use caster_state::studies::StudyCommit;

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub taken: Option<DateTime<Utc>>,
    /// The primary provider's quota reading.
    pub claude: Option<Usage>,
    /// The first executor's quota reading (its provider is the executor's name).
    pub exec: Option<Usage>,
    /// Quota readings over the last days, oldest first (the shared quota history).
    pub history: Vec<QuotaPoint>,
    pub integration: Option<Integration>,
    /// The orchestrator session, when one is found.
    pub orchestrator: Option<Orchestrator>,
    /// The orchestrator's subagents (lanes, reviews, merges, briefs); the pipeline reads them, no view lists them.
    pub agents: Vec<Agent>,
    /// Executor runs, the running ones first.
    pub runs: Vec<ExecRun>,
    pub slices: Vec<Slice>,
    pub questions: Vec<Question>,
    /// Commits on the integration branch that plan slices (legacy studies: "slices W3-W11"), with their bodies.
    pub studies: Vec<StudyCommit>,
    /// Every slice ID that reached a stage, over any horizon (so a planned slice is never one already done).
    pub known_ids: Vec<String>,
    /// Slices the state knows that have not started: (ID, title from the plan).
    pub planned: Vec<(String, String)>,
    /// When each question was added (the ledger's `ask.added` lines), by number.
    pub asked: BTreeMap<u32, DateTime<Utc>>,
    /// One line per source that failed this round ("git: ...").
    pub errors: Vec<String>,
    /// The `caster.status/1` snapshot this one was built from.
    pub status: StatusSnapshot,
}

#[derive(Debug, Clone, Default)]
pub struct Commit {
    pub sha: String,
    pub when: Option<DateTime<Utc>>,
    pub subject: String,
    pub pushed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Integration {
    pub branch: String,
    pub head: String,
    pub subject: String,
    /// Commits on the branch that the remote lacks, and the reverse.
    pub ahead: u32,
    pub behind: u32,
    /// Changed files in the integration worktree (a merge in progress shows here).
    pub dirty: u32,
    pub recent: Vec<Commit>,
}

/// The orchestrator: its session, and what its own transcript says.
#[derive(Debug, Clone, Default)]
pub struct Orchestrator {
    pub job: Job,
    /// The conversation, oldest first: the owner's prompts, its answers and tool calls, agents reporting back.
    pub feed: Vec<FeedItem>,
    /// The owner's prompts and its answers only, a longer window than the feed (tool calls never crowd it out):
    /// what the asks are read from.
    pub talk: Vec<FeedItem>,
    /// Claude Code's own recap of the session ("away summary"), the latest one.
    pub recap: String,
    pub recap_at: Option<DateTime<Utc>>,
    pub model: String,
    /// Context size of its last turn (input + cache read + cache write).
    pub context: u64,
    /// The last line written to its transcript.
    pub last: Option<DateTime<Utc>>,
    /// When the turn in progress began (the prompt or notification that started it), if one is open.
    pub turn_since: Option<DateTime<Utc>>,
    /// Its subagents running now.
    pub working: Vec<Agent>,
}

/// One executor run (`caster run`), from its lock and summary files.
#[derive(Debug, Clone, Default)]
pub struct ExecRun {
    /// The executor's name (`[[executors]] name`).
    pub executor: String,
    pub slice: String,
    pub running: bool,
    pub exit_code: Option<i64>,
    pub wall_s: Option<f64>,
    pub finished: Option<DateTime<Utc>>,
    /// The hand-off's `accepted` word ("yes", "no", "partly"), lower case.
    pub accepted: Option<String>,
    pub last: String,
}

impl ExecRun {
    /// The hand-off says the run's acceptance passed.
    pub fn accepted(&self) -> bool {
        matches!(self.accepted.as_deref(), Some("yes" | "true"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Briefed,
    Building,
    Built,
    Reviewed,
    Merged,
    Pushed,
}

impl Stage {
    pub const ALL: [Stage; 6] = [
        Stage::Briefed,
        Stage::Building,
        Stage::Built,
        Stage::Reviewed,
        Stage::Merged,
        Stage::Pushed,
    ];

    /// The stage a slice of `caster.status/1` is drawn at; a planned slice has none (it is a planned tile).
    pub fn from_state(s: caster_contracts::state::Stage) -> Option<Stage> {
        use caster_contracts::state::Stage as S;
        match s {
            S::Briefed => Some(Stage::Briefed),
            S::Building => Some(Stage::Building),
            S::Built => Some(Stage::Built),
            S::Reviewed => Some(Stage::Reviewed),
            S::Merged => Some(Stage::Merged),
            S::Pushed | S::SignedOff => Some(Stage::Pushed),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Stage::Briefed => "briefed",
            Stage::Building => "building",
            Stage::Built => "built",
            Stage::Reviewed => "reviewed",
            Stage::Merged => "merged",
            Stage::Pushed => "pushed",
        }
    }

    #[allow(dead_code)] // the flow zoom (part 2) labels its columns with it
    pub fn letter(self) -> char {
        match self {
            Stage::Briefed => 'B',
            Stage::Building => 'L',
            Stage::Built => 'C',
            Stage::Reviewed => 'R',
            Stage::Merged => 'M',
            Stage::Pushed => 'P',
        }
    }
}

/// A commit seen at one step of a slice: sha, subject, when.
#[derive(Debug, Clone, Default)]
pub struct Step {
    pub sha: String,
    pub subject: String,
    pub when: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct Slice {
    pub id: String,
    pub stage: Stage,
    /// The flags `caster.status/1` sets (stalled, cut, stale review ...).
    pub flags: Vec<Flag>,
    /// `claude`, an executor's name, or "" when no lane is known yet.
    pub who: String,
    pub brief: Option<Step>,
    pub lane: Option<Step>,
    /// The review record and when it was written.
    pub review: Option<(String, Option<DateTime<Utc>>)>,
    pub merge: Option<Step>,
    /// What is working on it right now ("lane", "review", "merge", or an executor's name).
    pub active: Option<String>,
    pub updated: Option<DateTime<Utc>>,
}

impl Slice {
    /// The most telling subject: the merge, else the lane commit, else the brief.
    pub fn subject(&self) -> &str {
        [&self.merge, &self.lane, &self.brief]
            .into_iter()
            .flatten()
            .map(|s| s.subject.as_str())
            .next()
            .unwrap_or("")
    }
}

/// One question of the owner's questions file, with its raw body for the card and the reader.
#[derive(Debug, Clone, Default)]
pub struct Question {
    pub number: String,
    pub title: String,
    /// Answer slots still empty.
    pub open: usize,
    pub total: usize,
    pub body: String,
}
