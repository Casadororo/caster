//! One parsed line of a stream-json output (`caster_formats::stream`).

use crate::economy::TokenUsage;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One parsed line of a stream-json output.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ExecEvent {
    /// For example `message`, `tool_call`, `tool_result`, `usage` or `end`.
    pub kind: String,
    pub ts: Option<DateTime<Utc>>,
    pub text: Option<String>,
    pub tool: Option<String>,
    pub usage: Option<TokenUsage>,
    pub session_id: Option<String>,
    /// The original line, for kinds the adapter does not model.
    pub raw: Option<Value>,
}
