//! Measurements over transcripts: cost, waits, initial context and forks (`measure.*`).

use crate::economy::{CostRow, TokenUsage};
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Usage of one model within one transcript.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ModelUsage {
    pub model: String,
    pub usage: TokenUsage,
}

/// The cost of one agent, from its transcript, deduplicated by message ID.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AgentCost {
    pub path: String,
    pub agent_id: Option<String>,
    pub agent_type: Option<String>,
    pub messages: u32,
    pub usage: TokenUsage,
    pub by_model: Vec<ModelUsage>,
    pub cost_eq: f64,
}

/// `measure cost` (`caster.measure.cost/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CostReport {
    /// `role` or `category`.
    pub by: String,
    pub agents: Vec<AgentCost>,
    pub rows: Vec<CostRow>,
    pub total: TokenUsage,
    pub cost_eq: f64,
}

/// One wait between two turns.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Wait {
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
    pub minutes: f64,
    pub category: String,
    pub detail: String,
}

/// `measure timeline` (`caster.measure.timeline/1`): the longest waits.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Timeline {
    pub path: String,
    pub total_minutes: f64,
    pub waits: Vec<Wait>,
}

/// The context of one run at turns 1, 10 and 20.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ContextRun {
    pub path: String,
    pub turn1: u64,
    pub turn10: Option<u64>,
    pub turn20: Option<u64>,
    pub docs_tokens: u64,
    pub code_tokens: u64,
}

/// `measure context` (`caster.measure.context/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct InitContext {
    pub runs: Vec<ContextRun>,
}

/// A leaf of a transcript's uuid/parentUuid tree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ForkLeaf {
    pub uuid: String,
    pub depth: u32,
    pub last: Option<DateTime<Utc>>,
}

/// `measure forks` (`caster.measure.forks/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ForkReport {
    pub path: String,
    /// More than one leaf means the conversation forked.
    pub leaves: Vec<ForkLeaf>,
    pub forks: u32,
}
