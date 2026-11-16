//! Sessions and subagents as the providers report them, session launches (architecture §7.2), and the session
//! feed `caster.session.feed/1` the desktop app shows (app.md §2.4).

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One agent session (`claude agents --json`, or a job state file).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SessionInfo {
    pub session_id: String,
    /// The job's short ID.
    pub short_id: String,
    pub name: String,
    pub cwd: String,
    /// The provider's state word, for example `running` or `waiting`.
    pub state: String,
    /// What the session waits on, when it waits.
    pub needs: String,
    pub background: bool,
    pub live: bool,
    pub started: Option<DateTime<Utc>>,
    pub updated: Option<DateTime<Utc>>,
    pub transcript: Option<String>,
}

/// One subagent of a session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SubagentInfo {
    pub agent_id: String,
    pub agent_type: String,
    pub description: String,
    pub model: String,
    /// `working`, `done`, `cut` or `stalled`.
    pub status: String,
    pub cwd: String,
    pub branch: String,
    pub started: Option<DateTime<Utc>>,
    pub last: Option<DateTime<Utc>>,
    pub transcript: Option<String>,
}

/// `session list` (`caster.session.list/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SessionList {
    pub sessions: Vec<SessionInfo>,
}

/// A session launch (`caster up`, through `SessionLauncher`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaunchRequest {
    pub cwd: String,
    pub prompt: String,
    /// Variables set in the session's environment.
    pub env: BTreeMap<String, String>,
    pub name: Option<String>,
}

/// A launched session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaunchedSession {
    pub short_id: String,
    pub name: Option<String>,
}

/// The kind of one item of a session feed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FeedKind {
    /// A message the owner typed into the session.
    You,
    /// A message the session's model wrote (Markdown).
    #[default]
    Said,
    /// A tool call, as a one-line description.
    Tool,
    /// A notice the session received from an agent or a hook.
    Notice,
    /// The end of a turn; the text gives its duration.
    TurnEnd,
    /// An API or session error.
    Error,
}

/// The session a feed follows, as its header shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct FeedSession {
    /// The job's short ID.
    pub short_id: String,
    pub name: String,
    /// The provider's state word, for example `running` or `waiting`.
    pub state: String,
    pub live: bool,
    /// A turn is in progress.
    pub busy: bool,
    /// What the session waits on, when it waits.
    pub needs: String,
    pub model: String,
    /// The tokens in the session's context at its last turn, when known.
    pub context: Option<u64>,
}

/// One item of a session feed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct FeedItem {
    /// A number stable for the life of the transcript, increasing with the item's place in it.
    pub seq: u64,
    pub when: Option<DateTime<Utc>>,
    pub kind: FeedKind,
    pub text: String,
}

/// The data contract name of [`SessionFeed`].
pub const SESSION_FEED_CONTRACT: &str = "caster.session.feed/1";

/// A session's conversation as a feed (`caster.session.feed/1`): a page of items, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SessionFeed {
    pub session: FeedSession,
    pub items: Vec<FeedItem>,
    /// A recap of what the items leave out, when the transcript holds one (for example a compaction summary).
    pub recap: Option<String>,
    /// Older items exist before the first one; ask for them before its `seq`.
    pub truncated: bool,
}
