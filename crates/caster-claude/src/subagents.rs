//! The subagents of a session, from their transcripts and metadata.

use crate::ClaudeHome;
use caster_contracts::session::SubagentInfo;

/// The session's subagents active within the last `recent_days`.
pub fn read(_home: &ClaudeHome, _session_id: &str, _recent_days: i64) -> Vec<SubagentInfo> {
    todo!("F5")
}
