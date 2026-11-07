//! The orchestrator session and its transcript feed: what the owner wrote, what the orchestrator answered, its
//! tool calls, agents reporting back, turns ending.

use caster_contracts::session::SessionInfo;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// The kind of one feed item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FeedKind {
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

/// One feed item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct FeedItem {
    pub when: Option<DateTime<Utc>>,
    pub kind: FeedKind,
    pub text: String,
}

/// A transcript's feed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Feed {
    pub feed: Vec<FeedItem>,
    /// The owner's and the orchestrator's messages only, over a longer window than `feed`.
    pub talk: Vec<FeedItem>,
    pub recap: String,
    pub recap_at: Option<DateTime<Utc>>,
    pub model: String,
    /// Context tokens of the last turn.
    pub context: u64,
    pub last: Option<DateTime<Utc>>,
    pub turn_since: Option<DateTime<Utc>>,
    /// Subagent ID to when it last reported that it ended.
    pub ended: HashMap<String, DateTime<Utc>>,
}

/// The orchestrator's session: by name or short ID (live first, newest first), else the one running in `repo`.
pub fn pick<'a>(_s: &'a [SessionInfo], _name: &str, _repo: &Path) -> Option<&'a SessionInfo> {
    todo!("F5")
}

/// The feed of transcript lines.
pub fn parse_feed(_lines: &[Value]) -> Feed {
    todo!("F5")
}
