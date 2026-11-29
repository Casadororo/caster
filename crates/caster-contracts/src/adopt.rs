//! Transactions, doctor reports, plugin facts and the outputs of `init`, `setup`, `uninstall`, `rollback` and
//! `doctor` (architecture §7.4, §8.2, §8.3, §16).

use crate::rules::Strength;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a transaction step does to its path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TxnAction {
    #[default]
    Create,
    Replace,
    /// An additive merge between `>>> caster` markers.
    Merge,
    /// A key-by-key JSON settings merge, journaled as `JsonEdit`s.
    JsonMerge,
    /// A git config change (`core.hooksPath`, `core.longpaths`).
    GitConfig,
    Delete,
}

/// One planned step, with its unified diff.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct TxnStep {
    pub path: String,
    pub action: TxnAction,
    pub diff: String,
}

/// A transaction's plan: what would change, as unified diffs. Printed before anything is written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct TxnPlan {
    pub id: String,
    pub label: String,
    pub steps: Vec<TxnStep>,
}

/// One JSON settings addition: a JSON pointer and the exact value added (architecture §16).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct JsonEdit {
    pub file: String,
    pub pointer: String,
    pub value: Value,
}

/// An applied or rolled-back transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct TxnResult {
    pub id: String,
    pub applied: Vec<String>,
    pub rolled_back: bool,
    pub json_edits: Vec<JsonEdit>,
    /// The journal directory.
    pub journal: String,
}

/// The state of a journaled transaction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TxnState {
    #[default]
    Planned,
    Applied,
    RolledBack,
    Failed,
}

/// A journaled transaction, for `rollback --list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct TxnSummary {
    pub id: String,
    pub label: String,
    pub created: Option<DateTime<Utc>>,
    pub state: TxnState,
    pub paths: u32,
}

/// The result of one doctor check.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CheckStatus {
    Pass,
    Skip,
    Warn,
    #[default]
    Fail,
}

/// One doctor check: an ID, a status, evidence and a fix command.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CheckResult {
    /// For example `GIT004`.
    pub id: String,
    /// For example `GIT`.
    pub family: String,
    pub status: CheckStatus,
    pub message: String,
    pub evidence: Vec<String>,
    pub fix: Option<String>,
}

impl CheckResult {
    pub fn new(id: &str, family: &str, status: CheckStatus, message: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            family: family.into(),
            status,
            message: message.into(),
            evidence: Vec::new(),
            fix: None,
        }
    }
}

/// A rule as live in this project (`doctor --rules`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RuleStatus {
    pub id: String,
    pub strength: Strength,
    pub live: bool,
    pub enforced_by: Vec<String>,
}

/// `doctor` (`caster.doctor/1`). Exit 10 when any check fails.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct DoctorReport {
    pub checks: Vec<CheckResult>,
    pub rules: Vec<RuleStatus>,
    /// The fix commands in order (`--fix-plan`).
    pub fix_plan: Vec<String>,
    pub ok: bool,
}

/// A plugin installation scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Scope {
    User,
    #[default]
    Project,
    Local,
}

/// One installed plugin.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PluginInfo {
    pub name: String,
    pub marketplace: String,
    pub version: String,
    pub scope: Scope,
    pub enabled: bool,
    pub path: Option<String>,
    /// The project directory of a project- or local-scope installation (`projectPath` in `claude plugin list
    /// --json`), when the list names it.
    pub project: Option<String>,
}

/// `init` (`caster.init/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct InitOutput {
    pub preset: String,
    pub plan: TxnPlan,
    /// None until the plan is applied (`--yes`, or a `y` on a TTY).
    pub result: Option<TxnResult>,
    /// Hook managers found and chained, by name.
    pub chained: Vec<String>,
    pub lfs: bool,
    /// The gate command `gate.verify` holds, or will hold once the plan applies.
    pub verify: String,
    /// `verify` is the bootstrap command init wrote because the preset has none: it passes until the owner sets
    /// the project's own.
    pub bootstrap: bool,
}

/// `setup` (`caster.setup/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SetupOutput {
    pub plan: TxnPlan,
    pub result: Option<TxnResult>,
    /// `local`, `github` or `none`.
    pub plugin_mode: String,
    pub plugin: Option<PluginInfo>,
    pub ops_dir: String,
    pub user_config: String,
}

/// `uninstall` (`caster.uninstall/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct UninstallOutput {
    pub scope: String,
    pub plan: TxnPlan,
    pub result: Option<TxnResult>,
}

/// `rollback` (`caster.rollback/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RollbackOutput {
    pub result: Option<TxnResult>,
    /// The journaled transactions (`--list`), or the one named transaction.
    pub transactions: Vec<TxnSummary>,
    /// True for `--list`, which restores nothing by design.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub listed: bool,
}

/// `specialist hire` (`caster.specialist.hire/1`): the owner act that adopts a specialist from its draft
/// (docs/design/specialists.md §6.1). The plan shows `caster.toml` and every new file of `specialists/<id>/` as
/// unified diffs before anything is written, with the charter slices it opens; `result` is set once the plan is
/// applied (`--yes`, or a `y` on a terminal), and then the commit, the act with the slices, and the plan commit
/// follow.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SpecialistHireOutput {
    /// The specialist's ID.
    pub id: String,
    /// The template the draft names: `visual` or `basic`.
    pub template: String,
    /// The draft directory read, relative to the main checkout with `/`.
    pub draft: String,
    /// The files of `specialists/<id>/` the template supplied because the draft had none, relative to that directory.
    pub from_template: Vec<String>,
    /// The writes, with paths relative to the integration worktree.
    pub plan: TxnPlan,
    /// None until the plan is applied.
    pub result: Option<TxnResult>,
    /// The integration branch the hire commits on, and the commit's subject (also before it is made).
    pub branch: String,
    pub subject: String,
    /// The hire commit's SHA; empty until it is made.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha: String,
    /// The `hire` owner act as recorded, with its provenance; none until it is.
    pub act: Option<crate::ledger::OwnerAct>,
    /// Whether the config block and the directory were committed, the act recorded and the slices opened.
    pub recorded: bool,
    /// The charter slices the act opens (before it is recorded, the ones it would open), in order, with the IDs and
    /// `depends` the charter path gives them: the Head's slices for the instruments and operators the template needs
    /// and the project lacks, then the specialist's preparation slices.
    pub slices: Vec<crate::flow::PlannedSlice>,
    /// The commit of the plan file alone that adds them, after the act: its subject (also before it is made) and its
    /// SHA (empty until it is made).
    pub plan_subject: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub plan_sha: String,
    /// Whether this run resumed a hire whose commit was made but whose act and slices were not recorded.
    pub resumed: bool,
}

/// `adopt commit` (`caster.adopt.commit/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AdoptCommitOutput {
    /// The integration branch the commit is on.
    pub branch: String,
    pub subject: String,
    /// The paths committed (or, with `--plan`, to commit), relative to the main root with `/`.
    pub paths: Vec<String>,
    /// The new commit's SHA; empty with `--plan` or when nothing was committed.
    pub sha: String,
    /// False when there was nothing to commit, and with `--plan`.
    pub committed: bool,
}
