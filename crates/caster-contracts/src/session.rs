//! Sessions and subagents as the providers report them, and session launches (architecture §7.2).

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
