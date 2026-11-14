//! Secondary executor runs (architecture §12) and the outputs of the `executor` ops.

use crate::adopt::{TxnPlan, TxnResult};
use crate::economy::TokenUsage;
use crate::flow::LintFinding;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The executor's handoff note (`build/<ID>/handoff.md`), parsed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Handoff {
    pub accepted: String,
    pub sha: String,
    pub text: String,
}

/// The summary of one executor run (`caster.run/1`, `<ops>/runs/<N>/<ID>.summary.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RunSummary {
    pub executor: String,
    pub id: String,
    pub session_id: Option<String>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub exit: Option<i32>,
    pub timed_out: bool,
    pub events: u64,
    pub tool_calls: u64,
    pub usage: Option<TokenUsage>,
    /// At most 2,000 characters.
    pub last_message: String,
    pub handoff: Option<Handoff>,
    pub branch_head: Option<String>,
}

/// One parsed line of an executor's stream.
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

/// The run lock, `<ops>/runs/<N>/<ID>.lock`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RunLock {
    pub pid: u32,
    pub started_at: DateTime<Utc>,
    pub host: String,
}

/// One configured executor, project and machine facts together.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ExecutorInfo {
    pub name: String,
    pub kind: String,
    /// Allowed by the project (`[executors.<name>] enabled`).
    pub enabled: bool,
    /// Configured on this machine (`[[executors]]`).
    pub configured: bool,
    pub clone: Option<String>,
    pub home: Option<String>,
    pub installed: bool,
    pub running: Option<String>,
}

/// `executor list` (`caster.executor.list/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ExecutorList {
    pub executors: Vec<ExecutorInfo>,
}

/// `executor runs` (`caster.executor.runs/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ExecutorRuns {
    pub runs: Vec<RunSummary>,
    pub next_cursor: Option<String>,
}

/// `executor clone` (`caster.executor.clone/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ExecutorClone {
    pub name: String,
    pub clone: String,
    pub branch: Option<String>,
    /// The sparse-checkout patterns written.
    pub sparse: Vec<String>,
    /// Leak lint findings over the visible tree.
    pub leaks: Vec<LintFinding>,
}

/// `executor install` (`caster.executor.install/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ExecutorInstall {
    pub name: String,
    pub plan: TxnPlan,
    pub result: Option<TxnResult>,
    /// The binaries linked into the PATH shim.
    pub shim: Vec<String>,
    /// What the vendor's hook does not cover, in plain words (Codex: its tool hook fails open).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// `executor smoke` (`caster.executor.smoke/1`). Exit 10 when the guard let the write through.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SmokeResult {
    pub name: String,
    /// False when the guard let a write outside the clone through (exit 10); the findings say why.
    pub ok: bool,
    pub logged_in: bool,
    pub guard_blocks: bool,
    pub findings: Vec<String>,
}

/// `executor fetch` (`caster.executor.fetch/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ExecutorFetch {
    pub name: String,
    pub id: String,
    /// `refs/caster/<name>/<ID>`.
    pub git_ref: String,
    pub sha: String,
}
