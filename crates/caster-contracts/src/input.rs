//! The `Input` of every op of architecture §8.2. Each derives `clap::Args` (the CLI), `Deserialize` (MCP and
//! `run_json`) and `JsonSchema` (the MCP `inputSchema`), so the CLI and MCP share one definition.
//!
//! The global flags of architecture §8.1 (`--json`, `--format`, `-C/--project`, `--config`, `--plan`,
//! `--dry-run`, `--yes`, `--quiet`, `--no-color`, `--timings`, `--contract`) belong to the CLI adapter, so no
//! input declares an argument with one of those names. Positional arguments that clap requires default to
//! empty in JSON; the op refuses an empty one with `USAGE`.

use crate::flow::{BriefMode, WorkflowKind};
use crate::review::DecisionValue;
use crate::state::{Flag, Stage};
use clap::{Args, ValueEnum};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The `init --preset` choice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, ValueEnum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PresetArg {
    /// Detect the preset from the repository.
    #[default]
    Auto,
    Rust,
    Node,
    Python,
    Go,
    Dotnet,
    Generic,
}

/// What `init` does with an existing hook manager.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, ValueEnum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum HooksMode {
    /// Run caster's check first, then the previous hooks.
    #[default]
    Chain,
    /// Refuse with `CONFIG_INVALID` and a remediation.
    Refuse,
}

/// How `setup` distributes the plugin.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, ValueEnum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PluginMode {
    /// The embedded plugin, materialised as a local marketplace.
    #[default]
    Local,
    /// The GitHub repository, at project scope.
    Github,
    None,
}

/// What `uninstall` removes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, ValueEnum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum UninstallScope {
    #[default]
    Project,
    Machine,
}

/// What `slice show` includes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, ValueEnum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum IncludePart {
    Evidence,
    Review,
    Brief,
}

/// How `measure cost` groups rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, ValueEnum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CostBy {
    #[default]
    Role,
    Category,
}

macro_rules! empty_input {
    ($(#[$doc:meta] $name:ident),* $(,)?) => {$(
        #[$doc]
        #[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
        #[serde(default)]
        #[non_exhaustive]
        pub struct $name {}
    )*};
}

empty_input!(
    /// `config validate`.
    ConfigValidateInput,
    /// `config paths`.
    ConfigPathsInput,
    /// `config migrate` (preview with the global `--plan`).
    ConfigMigrateInput,
    /// `schema list`.
    SchemaListInput,
    /// `version`.
    VersionInput,
    /// `recover`.
    RecoverInput,
    /// `lane list`.
    LaneListInput,
    /// `gate install`.
    GateInstallInput,
    /// `gate check`.
    GateCheckInput,
    /// `push` (preview with the global `--plan`).
    PushInput,
    /// `decision list`.
    DecisionListInput,
    /// `owner state`.
    OwnerStateInput,
    /// `ask release` (an owner act): the engine's waiting steps resume now.
    AskReleaseInput,
    /// `machine` (an owner act): the proof jobs the engine queued for the machine run now (specialists §8).
    MachineInput,
);

// ----- adopt -----

/// `init`: adopt caster in this repository, as one transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct InitInput {
    /// The preset for the gate and lane setup; `auto` detects it.
    #[arg(long, value_enum, default_value_t = PresetArg::Auto)]
    pub preset: PresetArg,
    /// The owner language: a locale preset (`en`, `pt-BR`) or `custom`.
    #[arg(long, value_name = "L")]
    pub lang: Option<String>,
    /// The project ID; defaults to the repository directory's slug.
    #[arg(long, value_name = "ID")]
    pub id: Option<String>,
    /// What to do with an existing hook manager.
    #[arg(long, value_enum, default_value_t = HooksMode::Chain)]
    pub hooks: HooksMode,
    /// The gate command `gate.verify` (one line); on an existing `caster.toml` only the value it already sets.
    #[arg(long, value_name = "CMD")]
    pub verify: Option<String>,
}

/// `setup`: the user config, the ops dir and the plugin, as one transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SetupInput {
    /// How to distribute the plugin.
    #[arg(long, value_enum, default_value_t = PluginMode::Local)]
    pub plugin: PluginMode,
    /// Also apply the economy profile at project scope.
    #[arg(long)]
    pub economy: bool,
}

/// `uninstall`: remove exactly what init or setup added.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct UninstallInput {
    #[arg(long, value_enum, default_value_t = UninstallScope::Project)]
    pub scope: UninstallScope,
}

/// `rollback <TXN>`: restore a journaled transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RollbackInput {
    /// The transaction ID.
    #[arg(value_name = "TXN", required_unless_present = "list")]
    pub txn: Option<String>,
    /// List the journaled transactions instead.
    #[arg(long)]
    pub list: bool,
}

/// `adopt commit`: one commit, on the integration branch, of the files init's last record names, through the gate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AdoptCommitInput {}

// ----- engine -----

/// `engine start`: start the project's engine as a detached process (an owner act).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineStartInput {}

/// `engine stop`: stop the project's engine; its running agent steps are cancelled and stay resumable (an owner
/// act).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineStopInput {
    /// Seconds to wait for the engine to release its lock (default 30); the request stands after the wait.
    #[arg(long, value_name = "S")]
    pub wait: Option<u32>,
}

/// `engine status`: the engine's state and its steps.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineStatusInput {
    /// The most steps to list, newest first (default 50).
    #[arg(long, value_name = "N")]
    pub limit: Option<u32>,
}

// ----- doctor, config, schema, report -----

/// `doctor`: run the checks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct DoctorInput {
    /// Run only these check IDs. Repeatable.
    #[arg(long = "check", value_name = "ID")]
    pub checks: Vec<String>,
    /// Show which rules are live in this project, with their strength.
    #[arg(long)]
    pub rules: bool,
    /// Print the fix commands in order.
    #[arg(long)]
    pub fix_plan: bool,
}

/// `config show`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ConfigShowInput {
    /// Show the effective values: defaults, presets and overrides applied.
    #[arg(long)]
    pub effective: bool,
}

/// `config get <KEY>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ConfigGetInput {
    /// A dotted key, for example `gate.verify`.
    #[arg(value_name = "K")]
    pub key: String,
}

/// `config explain <KEY>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ConfigExplainInput {
    /// A dotted key, for example `ids.track`.
    #[arg(value_name = "K")]
    pub key: String,
}

/// `schema show <NAME>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SchemaShowInput {
    /// A data contract, for example `caster.status.card/1`.
    #[arg(value_name = "N")]
    pub name: String,
}

/// `schema dump <DIR>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SchemaDumpInput {
    #[arg(value_name = "DIR")]
    pub dir: PathBuf,
}

/// `report`: write a redacted bundle.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReportInput {
    #[arg(long, value_name = "FILE")]
    pub out: Option<PathBuf>,
}

// ----- state -----

/// `status`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StatusInput {
    /// The StatusCard (`caster.status.card/1`).
    #[arg(long, conflicts_with = "full")]
    pub card: bool,
    /// The full snapshot (`caster.status/1`).
    #[arg(long)]
    pub full: bool,
}

/// `next`: ranked actions with ready payloads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct NextInput {
    #[arg(long, value_name = "N")]
    pub limit: Option<u32>,
}

/// `slice list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SliceListInput {
    #[arg(long, value_enum, value_name = "S")]
    pub stage: Option<Stage>,
    #[arg(long, value_name = "T")]
    pub track: Option<String>,
    /// Only slices updated since this date (`yyyy-mm-dd`).
    #[arg(long, value_name = "D")]
    pub since: Option<String>,
    #[arg(long, value_enum, value_name = "F")]
    pub flag: Option<Flag>,
    /// The `next_cursor` of the previous page.
    #[arg(long)]
    pub cursor: Option<String>,
    #[arg(long, value_name = "N")]
    pub limit: Option<u32>,
}

/// `slice show <ID>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SliceShowInput {
    #[arg(value_name = "ID")]
    pub id: String,
    /// What to include besides the row.
    #[arg(long, value_enum, value_delimiter = ',')]
    pub include: Vec<IncludePart>,
}

/// `slice explain <ID>`: the evidence chain behind the stage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SliceExplainInput {
    #[arg(value_name = "ID")]
    pub id: String,
}

/// `slice new <ID>`: add a planned slice to the plan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SliceNewInput {
    #[arg(value_name = "ID")]
    pub id: String,
    #[arg(long, value_name = "T")]
    pub title: Option<String>,
    #[arg(long, value_name = "ID", num_args = 1..)]
    pub depends: Vec<String>,
    /// The owner gate that covers it.
    #[arg(long, value_name = "G")]
    pub gate: Option<String>,
    /// Paths or globs the slice may touch.
    #[arg(long, value_name = "P", num_args = 1..)]
    pub touches: Vec<String>,
    /// The review lenses of this slice, replacing `[review] lenses`.
    #[arg(long, value_name = "L", num_args = 1..)]
    pub lenses: Vec<String>,
    /// The specialist class the slice works in.
    #[arg(long, value_name = "C")]
    pub class: Option<String>,
    /// The owner request (`R<n>`) the slice answers.
    #[arg(long, value_name = "R")]
    pub request: Option<String>,
    /// The routing rule that placed the slice (with `--route-why`).
    #[arg(long, value_name = "RULE")]
    pub route_rule: Option<String>,
    /// Why the routing rule placed the slice there.
    #[arg(long, value_name = "WHY")]
    pub route_why: Option<String>,
    /// Exam items (`<specialist>.<name>`) whose reference the slice moves: its proof runs them in report mode, and
    /// the merge waits for the owner's accept of their candidate goldens.
    #[arg(long, value_name = "ITEM", num_args = 1..)]
    pub rebaseline: Vec<String>,
    /// Also commit the plan file, alone, with the plan subject and a `Caster-Plan` trailer (through the gate hook).
    #[arg(long)]
    pub commit: bool,
}

/// `session list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SessionListInput {
    /// Include finished sessions.
    #[arg(long)]
    pub all: bool,
}

/// `budget`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BudgetInput {
    /// Regress quota deltas against `cost_eq` and report `n` and `r2`.
    #[arg(long)]
    pub calibrate: bool,
}

/// `quota`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct QuotaInput {
    /// One provider: `claude`.
    #[arg(long, value_name = "P")]
    pub provider: Option<String>,
    /// Include history over this span, for example `24h` or `7d`.
    #[arg(long, value_name = "H")]
    pub history: Option<String>,
}

/// `specialist list`: the project's specialists (docs/design/specialists.md §9.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SpecialistListInput {}

/// `specialist show <ID>`: one specialist, by ID or display name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SpecialistShowInput {
    /// Its ID (the key of `[specialists.<id>]`) or its display name.
    #[arg(value_name = "ID")]
    pub id: String,
}

/// `specialist hire <ID> [--from build/hire/<ID>]` (an owner act): write the draft's config block and directory,
/// commit them and record the act (docs/design/specialists.md §6.1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SpecialistHireInput {
    /// The new specialist's ID, the key of `[specialists.<id>]`.
    #[arg(value_name = "ID")]
    pub id: String,
    /// The draft directory: only `build/hire/<ID>` of the main checkout, which is also the default.
    #[arg(long, value_name = "DIR")]
    pub from: Option<String>,
}

/// `proof show <ID>`: a slice's proof receipts, newest first (docs/design/specialists.md §9.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProofShowInput {
    /// The slice, or `remeasure` for the engine's re-measures of the proof environment.
    #[arg(value_name = "ID")]
    pub id: String,
}

/// `evidence file <ID> <SHA> <RUN> <FILE>`: one file of a run's evidence, by its manifest entry only, or one golden
/// of the receipt at its integration head, a rubric's or the current golden of an item it ran in report mode
/// (docs/design/specialists.md §6.5, §7.4, §9.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EvidenceFileInput {
    /// The slice, or `remeasure` for the engine's re-measures of the proof environment.
    #[arg(value_name = "ID")]
    pub id: String,
    /// The commit the run measured (a receipt's `subject`): 8 to 64 hex digits of it.
    #[arg(value_name = "SHA")]
    pub sha: String,
    /// The run: its evidence directory's name, as `proof show` gives it (the item, then `@<key>=<value>` per value),
    /// or `golden` for a golden of the receipt.
    #[arg(value_name = "RUN")]
    pub run: String,
    /// The file, exactly as the run's manifest names it (`/`-separated); for `golden`, the golden's repository path
    /// as `proof show` lists it.
    #[arg(value_name = "FILE")]
    pub file: String,
}

// ----- brief -----

/// `brief new <ID>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BriefNewInput {
    #[arg(value_name = "ID")]
    pub id: String,
    #[arg(long, value_enum, default_value_t = BriefMode::Full)]
    pub mode: BriefMode,
}

/// `brief lint [<ID>|--all]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BriefLintInput {
    #[arg(value_name = "ID", required_unless_present = "all", conflicts_with = "all")]
    pub id: Option<String>,
    #[arg(long)]
    pub all: bool,
}

/// `brief show <ID>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BriefShowInput {
    #[arg(value_name = "ID")]
    pub id: String,
    /// One section only.
    #[arg(long, value_name = "S")]
    pub section: Option<String>,
    /// Recover the brief from a transcript instead of the integration branch.
    #[arg(long, value_name = "F")]
    pub from_transcript: Option<PathBuf>,
}

/// `brief commit <ID>...`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BriefCommitInput {
    #[arg(value_name = "ID", required = true)]
    pub ids: Vec<String>,
    /// The summary in the commit subject (by default `Brief <IDs>: <SUMMARY>`); the subject shape and the
    /// trailers come from the project's commit conventions, and `--plan` prints the subject.
    #[arg(short = 'm', long = "message", value_name = "SUMMARY")]
    pub summary: String,
}

// ----- lane -----

/// `lane plan <ID>`: the exact Agent launch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LanePlanInput {
    #[arg(value_name = "ID")]
    pub id: String,
    #[arg(long, value_name = "SHA")]
    pub base: Option<String>,
    /// Commits to cherry-pick first. Repeatable.
    #[arg(long = "pick", value_name = "SHA")]
    pub picks: Vec<String>,
    /// A prompt for `general-purpose` that carries the whole lane contract.
    #[arg(long)]
    pub inline: bool,
    /// Continue from a surviving worktree.
    #[arg(long, value_name = "DIR")]
    pub resume: Option<PathBuf>,
}

/// `lane setup [DIR]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneSetupInput {
    /// The worktree; defaults to the current one.
    #[arg(value_name = "DIR")]
    pub dir: Option<PathBuf>,
    /// Record this lane's slice ID.
    #[arg(long, value_name = "ID")]
    pub id: Option<String>,
    /// Record, link and copy, but run no `[lane] setup` command: the engine's launch, which runs them as a job
    /// (docs/design/engine.md §3.4). Not on the command line.
    #[arg(skip)]
    pub no_steps: bool,
}

/// `lane commit <ID>`: commit through the main root's gate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneCommitInput {
    #[arg(value_name = "ID")]
    pub id: String,
    #[arg(short = 'm', long = "message", value_name = "SUMMARY")]
    pub summary: String,
}

/// `lane report <ID>`: record a lane report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneReportInput {
    #[arg(value_name = "ID")]
    pub id: String,
    /// Read the report from stdin.
    #[arg(long, conflicts_with = "file")]
    pub stdin: bool,
    #[arg(long, value_name = "F")]
    pub file: Option<PathBuf>,
}

/// `lane show <ID>`: the recorded report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneShowInput {
    #[arg(value_name = "ID")]
    pub id: String,
}

/// `lane clean`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneCleanInput {
    /// Remove the worktrees of merged lanes.
    #[arg(long)]
    pub merged: bool,
}

// ----- gate -----

/// `gate run`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GateRunInput {
    #[arg(long, conflicts_with = "full")]
    pub fast: bool,
    #[arg(long)]
    pub full: bool,
    /// Called from the git hook.
    #[arg(long)]
    pub hook: bool,
    /// Run detached and return `GATE_RUNNING`; then `gate wait`.
    #[arg(long)]
    pub detach: bool,
    /// Say which mode and command would run, and why.
    #[arg(long)]
    pub explain: bool,
}

/// `gate wait`: block for a detached gate, up to 540 s per call.
#[derive(Debug, Clone, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GateWaitInput {
    #[arg(long, value_name = "SECS", default_value_t = 540, value_parser = clap::value_parser!(u64).range(1..=540))]
    #[schemars(range(min = 1, max = 540))]
    pub timeout: u64,
}

impl Default for GateWaitInput {
    fn default() -> Self {
        Self { timeout: 540 }
    }
}

/// `gate last`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GateLastInput {
    /// A tree ID; defaults to the index's tree.
    #[arg(long, value_name = "T")]
    pub tree: Option<String>,
}

/// `accept <ID>`: run the committed brief's acceptance lines.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AcceptInput {
    #[arg(value_name = "ID")]
    pub id: String,
    /// Run in this directory instead of the current worktree.
    #[arg(long, value_name = "DIR")]
    pub on: Option<PathBuf>,
}

// ----- review -----

/// `review packet <ID>`: claims only; records the packet hash.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewPacketInput {
    #[arg(value_name = "ID")]
    pub id: String,
    #[arg(long, value_name = "SHA")]
    pub sha: Option<String>,
    /// The engine's review step whose staged evidence copy the packet names (its listing
    /// `@ops/engine/steps/<step>.evidence.json`, docs/design/specialists.md §7.4). Only the engine's review step
    /// passes one: not on the command line, nor in the schema.
    #[arg(skip)]
    #[schemars(skip)]
    pub evidence_step: Option<String>,
}

/// `review record <ID>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewRecordInput {
    #[arg(value_name = "ID")]
    pub id: String,
    #[arg(long, conflicts_with = "file")]
    pub stdin: bool,
    #[arg(long, value_name = "F")]
    pub file: Option<PathBuf>,
}

/// `review decide <ID> <N> fix|no-change|later`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewDecideInput {
    #[arg(value_name = "ID")]
    pub id: String,
    /// The finding number.
    #[arg(value_name = "N")]
    pub n: u32,
    #[arg(value_enum, value_name = "DECISION")]
    pub decision: DecisionValue,
    #[arg(long, value_name = "T")]
    pub reason: Option<String>,
}

/// `review check [<ID>|--all]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewCheckInput {
    #[arg(value_name = "ID", required_unless_present = "all", conflicts_with = "all")]
    pub id: Option<String>,
    #[arg(long)]
    pub all: bool,
}

/// `review show <ID>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewShowInput {
    #[arg(value_name = "ID")]
    pub id: String,
    /// A short digest instead of the whole review.
    #[arg(long)]
    pub digest: bool,
}

// ----- merge, push -----

/// `merge plan <ID>...`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergePlanInput {
    #[arg(value_name = "ID", required = true)]
    pub ids: Vec<String>,
}

/// `merge stage <ID>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergeStageInput {
    #[arg(value_name = "ID")]
    pub id: String,
}

/// `merge finish <ID>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergeFinishInput {
    #[arg(value_name = "ID")]
    pub id: String,
    #[arg(long, value_name = "T")]
    pub summary: Option<String>,
}

/// `merge abort <ID>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergeAbortInput {
    #[arg(value_name = "ID")]
    pub id: String,
}

// ----- owner -----

/// `ask add`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AskAddInput {
    #[arg(long)]
    pub title: String,
    #[arg(long)]
    pub question: String,
    #[arg(long)]
    pub context: Option<String>,
    /// An option as `K=TEXT`. Repeatable.
    #[arg(long = "option", value_name = "K=TEXT")]
    pub options: Vec<String>,
    /// The option key used until the owner answers.
    #[arg(long, value_name = "K")]
    pub default: Option<String>,
    #[arg(long, value_name = "ID", num_args = 1..)]
    pub blocks: Vec<String>,
    /// The group the question goes in (default Open). A specialist's engine step asks in its specialist's ID
    /// whatever it gives; any other asker's group that names a specialist becomes Open.
    #[arg(long, value_name = "G")]
    pub group: Option<String>,
}

/// `ask list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AskListInput {
    /// Only open questions.
    #[arg(long)]
    pub open: bool,
    #[arg(long)]
    pub cursor: Option<String>,
    #[arg(long, value_name = "N")]
    pub limit: Option<u32>,
}

/// `ask answer <N> <TEXT>` (an owner act).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AskAnswerInput {
    #[arg(value_name = "N")]
    pub n: u32,
    #[arg(value_name = "TEXT")]
    pub text: String,
}

/// `ask board`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AskBoardInput {
    /// Write the board as HTML to this file.
    #[arg(long, value_name = "OUT")]
    pub html: Option<PathBuf>,
}

/// `decision add`: from an answered question (ops), or free text (an owner act).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct DecisionAddInput {
    #[arg(long, value_name = "N", conflicts_with = "text")]
    pub from_question: Option<u32>,
    #[arg(value_name = "TEXT", required_unless_present = "from_question")]
    pub text: Option<String>,
}

/// `hold [NAME]` (an owner act): holds all work, or, with a specialist's ID or display name, that specialist alone
/// (docs/design/specialists.md §9.4, R-SPEC-05).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct HoldInput {
    /// The specialist to hold, by ID or display name: it starts nothing until `caster go <name>`, while the others,
    /// the Head and the hold on all work are untouched. A name no specialist has is refused, never read as a reason.
    #[arg(value_name = "NAME")]
    pub specialist: Option<String>,
    #[arg(long, value_name = "R")]
    pub reason: Option<String>,
}

/// `go [NAME]` (an owner act): lifts the hold on all work; with a specialist's ID or display name, lifts that
/// specialist's hold alone; with `--request`, lets one request's held quote into the plan (docs/design/specialists.md
/// §5.1). Neither of the last two moves the hold on all work.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GoInput {
    /// The specialist whose hold to lift, by ID or display name. A name no specialist has is refused, never read as
    /// a reason.
    #[arg(value_name = "NAME", conflicts_with = "request")]
    pub specialist: Option<String>,
    #[arg(long, value_name = "R")]
    pub reason: Option<String>,
    /// The request, `R<n>`, whose quote waits for the owner's go (more tasks than `[owner] quote_hold_over`): its
    /// planned slices go into the plan. The hold on all work stays as it is.
    #[arg(long, value_name = "REQUEST")]
    pub request: Option<String>,
}

/// `signoff <GATE>` (an owner act).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SignoffInput {
    #[arg(value_name = "GATE")]
    pub gate: String,
    #[arg(long, value_name = "R")]
    pub reason: Option<String>,
}

/// `allow-protected <ID>` (an owner act): lift the protected-path refusal for this slice and these paths.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AllowProtectedInput {
    #[arg(value_name = "ID")]
    pub id: String,
    /// A protected path glob. Repeatable.
    #[arg(long = "path", value_name = "GLOB")]
    pub paths: Vec<String>,
    /// The refused commit: at least the first 8 hex digits of the sha the slice's latest refusal prints. A
    /// specialist's directory and the instrument paths need it.
    #[arg(long, value_name = "SHA")]
    pub sha: Option<String>,
    /// An exam change to accept as a loosening, `<item>.<field>=<value>`. Repeatable; needs --sha.
    #[arg(long = "loosen", value_name = "ITEM.FIELD=VALUE")]
    pub loosen: Vec<String>,
}

/// `baseline accept <ID> <SHA>` (an owner act): accept the candidate goldens of the items the slice's plan entry
/// rebaselines, at the commit its `REBASELINE_PENDING` refusal names; or `baseline accept --env <SHA>`: accept the
/// environment's re-measure the engine ran on that integration head, its goldens and noise floors captured again
/// (docs/design/specialists.md §6.5).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BaselineAcceptInput {
    /// The slice; not with --env.
    #[arg(value_name = "ID", required_unless_present = "env", conflicts_with = "env")]
    pub id: Option<String>,
    /// The refused commit: at least the first 8 hex digits of the sha the slice's `REBASELINE_PENDING` refusal
    /// prints.
    #[arg(value_name = "SHA", required_unless_present = "env", conflicts_with = "env")]
    pub sha: Option<String>,
    /// The environment's re-measure instead: at least the first 8 hex digits of the integration head it ran on, as
    /// its card prints them.
    #[arg(long, value_name = "SHA")]
    pub env: Option<String>,
}

/// `attest-private` (an owner act): the origin at this remote URL is private.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AttestPrivateInput {
    /// The remote name; defaults to `git.remote`.
    #[arg(long, value_name = "R")]
    pub remote: Option<String>,
}

/// `request <NAME>... <TEXT>` (an owner act): ask specialists by name (docs/design/specialists.md §5.1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RequestInput {
    /// A specialist's ID or display name, or `head` for the Head. Several names make one request to all of them.
    #[arg(value_name = "NAME", required = true, num_args = 1..)]
    pub to: Vec<String>,
    /// What the owner asks, in their own words.
    #[arg(value_name = "TEXT", required = true)]
    pub text: String,
}

/// `cancel <REQUEST>` (an owner act): withdraw an open request, or drop the quote of one that waits for the owner's go
/// (docs/design/specialists.md §5.1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CancelInput {
    /// The request's ID, `R<n>`, as `caster request` printed it.
    #[arg(value_name = "REQUEST")]
    pub request: String,
}

/// `charter open <SPECIALIST> <GOAL>` (an owner act): open the specialist's next charter slice, `<TRACK>0-S<n>`
/// (docs/design/specialists.md §9.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CharterOpenInput {
    /// The specialist's ID or display name, or `head` for the Head.
    #[arg(value_name = "SPECIALIST")]
    pub specialist: String,
    /// What the charter slice is to change, in the owner's words; it is the slice's title.
    #[arg(value_name = "GOAL")]
    pub goal: String,
    /// Also commit the plan file, alone, with the plan subject and a `Caster-Plan` trailer (through the gate hook).
    #[arg(long)]
    pub commit: bool,
}

/// `queue note <TEXT>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct QueueNoteInput {
    #[arg(value_name = "TEXT")]
    pub text: String,
}

/// `queue show`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct QueueShowInput {
    /// `yyyy-mm-dd`; defaults to today.
    #[arg(long, value_name = "D")]
    pub date: Option<String>,
}

// ----- measure, workflow -----

/// `measure cost <TARGET>...`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MeasureCostInput {
    /// Transcripts, agent IDs or slice IDs.
    #[arg(value_name = "TARGET", required = true)]
    pub targets: Vec<String>,
    #[arg(long, value_enum, default_value_t = CostBy::Role)]
    pub by: CostBy,
    /// Compare the targets side by side.
    #[arg(long)]
    pub compare: bool,
}

/// `measure timeline <TARGET>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MeasureTimelineInput {
    #[arg(value_name = "TARGET")]
    pub target: String,
    #[arg(long, value_name = "N")]
    pub top: Option<u32>,
}

/// `measure context <RUN>...`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MeasureContextInput {
    #[arg(value_name = "RUN", required = true)]
    pub runs: Vec<String>,
}

/// `measure forks <TRANSCRIPT>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MeasureForksInput {
    #[arg(value_name = "TRANSCRIPT")]
    pub transcript: PathBuf,
}

/// `workflow render lanes|review-fix`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct WorkflowRenderInput {
    #[arg(value_enum, value_name = "KIND")]
    pub kind: WorkflowKind,
    #[arg(long, value_name = "ID", num_args = 1..)]
    pub ids: Vec<String>,
    #[arg(long, value_name = "FILE")]
    pub out: Option<PathBuf>,
}
