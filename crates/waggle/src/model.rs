//! The snapshot the collector builds and the UI draws. Plain data, no I/O.

use chrono::{DateTime, Utc};

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Snapshot {
    pub taken: Option<DateTime<Utc>>,
    pub claude: Option<Usage>,
    pub kimi: Option<Usage>,
    /// Quota readings over the last days, oldest first (waggle's own history file).
    pub history: Vec<QuotaPoint>,
    pub integration: Option<Integration>,
    /// The orchestrator session, when a background job with its name exists.
    pub orchestrator: Option<Orchestrator>,
    /// The orchestrator's subagents (lanes, reviews, merges, briefs); the pipeline reads them, no view lists them.
    pub agents: Vec<Agent>,
    pub kimi_runs: Vec<KimiRun>,
    pub slices: Vec<Slice>,
    pub questions: Vec<Question>,
    /// Commits on the integration branch that plan slices (studies: "slices W3-W11", "8 slices (E1 ..."), with
    /// their bodies, over a longer horizon than the slice list.
    pub studies: Vec<StudyCommit>,
    /// Every slice ID the integration branch named over that horizon (so a planned slice is never one already done).
    pub known_ids: Vec<String>,
    /// One line per source that failed this round ("git: ...").
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Window {
    pub label: String,
    /// 0-100.
    pub used: f64,
    pub resets: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Usage {
    pub windows: Vec<Window>,
    /// When this reading was taken (it may be an older cached one).
    pub read_at: DateTime<Utc>,
    /// Why the reading is stale or missing ("token expired", "http 429").
    pub note: Option<String>,
}

/// One past reading of one vendor: (window label, percent used) pairs.
#[derive(Debug, Clone, serde::Serialize)]
pub struct QuotaPoint {
    pub source: String,
    pub at: DateTime<Utc>,
    pub windows: Vec<(String, f64)>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Commit {
    pub sha: String,
    pub when: Option<DateTime<Utc>>,
    pub subject: String,
    pub pushed: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Integration {
    pub branch: String,
    pub head: String,
    pub subject: String,
    /// Commits on the branch that origin lacks, and the reverse.
    pub ahead: u32,
    pub behind: u32,
    /// Changed files in the integration worktree (a merge in progress shows here).
    pub dirty: u32,
    pub recent: Vec<Commit>,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Job {
    pub short: String,
    pub name: String,
    pub state: String,
    pub detail: String,
    /// What the session says it needs from the owner (Claude Code fills it when the job is blocked).
    pub needs: String,
    pub cwd: String,
    pub session_id: String,
    pub updated: Option<DateTime<Utc>>,
    pub tokens: u64,
    /// Background tasks (agents, shells) the session has running.
    pub tasks: u64,
    /// A live process holds the session.
    pub live: bool,
    /// The live process reports busy (vs idle).
    pub busy: bool,
}

impl Job {
    pub fn needs_input(&self) -> bool {
        let s = self.state.to_lowercase();
        s.contains("need") || s.contains("input") || s.contains("blocked") || s.contains("approval")
    }
}

/// The orchestrator: its job, and what its own transcript says.
#[derive(Debug, Clone, Default, serde::Serialize)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Feed {
    /// The owner wrote.
    You,
    /// The orchestrator answered.
    Said,
    /// The orchestrator called a tool.
    Tool,
    /// A background agent or task reported (finished, stopped, failed).
    Notice,
    /// A turn ended (the text is its duration).
    TurnEnd,
    /// An API error (a usage limit, an overload).
    Error,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct FeedItem {
    pub when: Option<DateTime<Utc>>,
    pub kind: Feed,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum AgentStatus {
    Running,
    Cut,
    Stalled,
    Done,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Agent {
    /// The subagent's id (`agent-<id>.jsonl`); task notifications name it as their task id.
    pub id: String,
    pub job: String,
    pub description: String,
    pub model: String,
    pub status: AgentStatus,
    pub cwd: String,
    pub branch: String,
    pub started: Option<DateTime<Utc>>,
    pub last: Option<DateTime<Utc>>,
    /// Context size of the last turn (input + cache read + cache write).
    pub context: u64,
    pub turns: u64,
    /// What it did last: its last text, or its last tool call.
    pub activity: String,
}

impl Agent {
    /// "Lane", "Review", "Merge", "Brief" or "Task", from the description the orchestrator gave it.
    pub fn role(&self) -> &'static str {
        let d = self.description.to_lowercase();
        if d.starts_with("lane") {
            "lane"
        } else if d.starts_with("merge") {
            "merge"
        } else if d.contains("brief") {
            "brief"
        } else if d.contains("review") {
            "review"
        } else {
            "task"
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct KimiRun {
    pub slice: String,
    pub running: bool,
    pub exit_code: Option<i64>,
    pub wall_s: Option<f64>,
    pub finished: Option<DateTime<Utc>>,
    pub accepted: Option<String>,
    pub last: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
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
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Step {
    pub sha: String,
    pub subject: String,
    pub when: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Slice {
    pub id: String,
    pub stage: Stage,
    /// "claude", "kimi" or "" when no lane is known yet.
    pub who: String,
    pub brief: Option<Step>,
    pub lane: Option<Step>,
    /// The review file (`<key>_review.md`) and when it was written.
    pub review: Option<(String, Option<DateTime<Utc>>)>,
    pub merge: Option<Step>,
    /// What is working on it right now ("lane", "review", "merge", "kimi").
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

/// A commit that plans slices: a study's lane or merge commit, with its body.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct StudyCommit {
    pub sha: String,
    pub when: Option<DateTime<Utc>>,
    pub subject: String,
    pub body: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Question {
    pub number: String,
    pub title: String,
    /// Unanswered "Resposta:" lines.
    pub open: usize,
    pub total: usize,
    pub body: String,
}
