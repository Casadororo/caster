//! The app's own IPC types (docs/design/app.md §3.6). They follow the contract rules of architecture §7: every
//! struct derives `Default`, carries `#[serde(default)]` and is `#[non_exhaustive]`; enums are `#[non_exhaustive]`.
//! Their JSON Schemas go into `ipc.json`, from which `cargo xtask app gen` writes the TypeScript types.

use caster_contracts::CasterError;
use caster_contracts::economy::Verdict;
use caster_contracts::session::SessionFeed;
use caster_contracts::state::{StatusCard, StatusSnapshot};
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// `app_info`: the app's version, the owner check, the settings and where the user config lives.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AppInfo {
    pub version: String,
    /// The version of the `caster` CLI beside the app or on PATH, when one answers.
    pub caster_cli: Option<String>,
    pub owner: OwnerCheck,
    pub settings: Settings,
    /// Whether the app runs its `--smoke` self-test.
    pub smoke: bool,
    /// A toast click asks a newly created page to open Needs you.
    pub open_needs: bool,
    /// The user config file the projects come from, when one exists.
    pub user_config: Option<String>,
}

/// The owner check of §4.1. `reasons` are fixed strings, one per failed condition; `acts` is true when none failed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct OwnerCheck {
    pub acts: bool,
    pub reasons: Vec<String>,
    /// How the app was started: `caster app`, `explorer` or `other` (the launch proof of §4.1).
    pub launch: String,
}

/// One IPC command or emitted event in the trace. Event records have no arguments and `event` set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct TraceEntry {
    pub at: DateTime<Utc>,
    pub command: String,
    pub args: Value,
    pub duration_ms: u64,
    pub ok: bool,
    /// The caster error code, or `IPC` for an argument/transport error.
    pub error: Option<String>,
    pub event: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct DiagnosticVersions {
    pub app: String,
    pub cli: Option<String>,
    pub plugin_tree: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct DiagnosticPaths {
    pub data_dir: String,
    pub user_config: Option<String>,
    pub ops_dir: Option<String>,
}

/// One owner-check input, with the fact that determined its verdict.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct OwnerFact {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

/// `diagnostics_get`: the redacted debug package, also rendered by `diagnostics_copy`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Diagnostics {
    pub versions: DiagnosticVersions,
    pub paths: DiagnosticPaths,
    pub owner: OwnerCheck,
    pub owner_facts: Vec<OwnerFact>,
    /// The last 200 records, errors first.
    pub trace: Vec<TraceEntry>,
    /// The last 50 lines, oldest to newest.
    pub app_log: Vec<String>,
}

/// `projects_list` and the `projects:changed` event: every project, focused one named.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProjectsView {
    pub at: DateTime<Utc>,
    pub focused: Option<String>,
    pub projects: Vec<ProjectEntry>,
}

/// Whether a project's `caster.toml` loaded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ConfigState {
    #[default]
    Ok,
    Missing,
    Invalid,
}

/// One project card: the project's `caster.status.card/1` plus the badges computed from it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProjectEntry {
    pub id: String,
    pub name: String,
    pub repo: String,
    pub config: ConfigState,
    /// Why the config did not load, or why the last round failed.
    pub error: Option<CasterError>,
    /// The last snapshot's card; absent until the first round, and for a project whose config did not load.
    pub card: Option<StatusCard>,
    pub badges: Badges,
    pub milestone: String,
}

/// Counts and flags drawn on a card, computed from the snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Badges {
    /// Everything that waits on the owner: the hold, open questions, waiting gates, protected requests, sessions
    /// waiting for input and a budget verdict other than `go`.
    pub needs_you: u32,
    pub questions: u32,
    pub gates: u32,
    pub protected: u32,
    pub hold: bool,
    pub running: u32,
    pub merge: u32,
    pub review: u32,
    pub decide: u32,
    pub verdict: Verdict,
    /// The orchestrator session's state word, when one was found.
    pub session: Option<String>,
    /// The snapshot's error lines.
    pub errors: u32,
}

/// The colour theme: Windows' choice, or one the owner picked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

/// `settings.json` (§3.11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Settings {
    pub theme: Theme,
    pub notifications: bool,
    pub close_to_tray: bool,
    /// Whether the owner allows the `devtools_open` command.
    pub devtools: bool,
    /// Compose drafts by project ID. Secret-matching drafts are held in memory only.
    pub drafts: BTreeMap<String, String>,
    /// The launcher's owner language: the default `--lang` of a new project's `caster init` (§11.2).
    pub owner_language: OwnerLanguage,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            notifications: false,
            close_to_tray: true,
            devtools: false,
            drafts: BTreeMap::new(),
            owner_language: OwnerLanguage::En,
        }
    }
}

/// The argument of `settings_set`: the keys to change, each optional. Unknown keys are refused.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct SettingsPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<Theme>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notifications: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub close_to_tray: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub devtools: Option<bool>,
    /// Drafts to replace by project ID; an empty draft removes that project's saved text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drafts: Option<BTreeMap<String, String>>,
    /// The launcher's owner language (`en` or `pt-BR`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_language: Option<OwnerLanguage>,
}

/// The `feed:appended` event: new items, or a replacement page when the transcript started a new life.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct FeedAppended {
    pub project: String,
    pub feed: SessionFeed,
    /// Drop every item currently shown before applying `feed`.
    pub replaced: bool,
}

/// The `status:changed` event: the focused project's new snapshot, and the marks of the files the snapshot does not
/// cover.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StatusChanged {
    pub project: String,
    pub status: StatusSnapshot,
    pub marks: ReadMarks,
}

/// Marks of the files behind the reads no snapshot field follows (§3.8): the decisions file and the queue folder.
/// Each is an opaque digest of sizes and modification times (empty when absent), so a screen re-reads `decisions`
/// or `queue_show` only when its mark changed. A round whose marks moved is announced even when its snapshot did not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReadMarks {
    pub decisions: String,
    pub queue: String,
}

/// The history span of the `quota` command: one of three, so the argument is never free text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub enum HistorySpan {
    #[serde(rename = "90m")]
    Recent,
    #[default]
    #[serde(rename = "24h")]
    Day,
    #[serde(rename = "7d")]
    Week,
}

impl HistorySpan {
    /// The span as `caster quota --history` takes it.
    pub fn as_str(self) -> &'static str {
        match self {
            HistorySpan::Recent => "90m",
            HistorySpan::Day => "24h",
            HistorySpan::Week => "7d",
        }
    }
}

/// How loud an `app:notice` is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NoticeLevel {
    #[default]
    Info,
    Warn,
    Error,
}

/// The `app:notice` event: a background job failed, a refresh was skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Notice {
    pub level: NoticeLevel,
    pub text: String,
}

/// One screen the `--smoke` self-test visited (§6.4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SmokeScreen {
    /// The screen's name in the rail (`projects`).
    pub name: String,
    /// How many `data-testid` landmarks it showed once its data arrived.
    pub landmarks: u32,
    /// How many project cards it showed.
    pub cards: u32,
    /// How long it took to show its data, in milliseconds.
    pub ms: u32,
    /// Whether it showed its data with no error.
    pub ok: bool,
}

/// The argument of `smoke_report`: what the page saw during the `--smoke` self-test (§6.4). Rust completes it
/// into the [`SmokeReport`] it writes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct SmokePage {
    pub screens: Vec<SmokeScreen>,
    /// `window.onerror` messages and unhandled rejections.
    pub errors: Vec<String>,
    /// Every `securitypolicyviolation` the page saw: the directive and the blocked resource.
    pub csp_violations: Vec<String>,
}

/// One process in a `--measure-tray` memory sample.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SmokeProcessMemory {
    pub pid: u32,
    pub name: String,
    pub role: String,
    pub working_set_bytes: u64,
    pub private_working_set_bytes: Option<u64>,
}

/// The `--smoke` report file (§3.6, §6.4): the page's [`SmokePage`], plus the page origin and every file the app
/// wrote, which only Rust knows. The page never sends these two, so the IPC takes no path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SmokeReport {
    pub screens: Vec<SmokeScreen>,
    pub errors: Vec<String>,
    /// The page origin from the window's URL (`http://tauri.localhost` with `custom-protocol`).
    pub origin: String,
    pub csp_violations: Vec<String>,
    /// Every file the app wrote.
    pub written: Vec<String>,
    /// Process-tree working set in bytes with the window open.
    pub memory_open: Option<u64>,
    /// Process-tree private working set in bytes with the window open.
    pub memory_open_private: Option<u64>,
    pub memory_open_processes: Vec<SmokeProcessMemory>,
    /// Process-tree working set in bytes after ten seconds closed to the tray.
    pub memory_tray: Option<u64>,
    /// Process-tree private working set in bytes after ten seconds closed to the tray.
    pub memory_tray_private: Option<u64>,
    pub memory_tray_processes: Vec<SmokeProcessMemory>,
    /// Whether the window was gone before the tray sample.
    pub webview_destroyed: Option<bool>,
    /// Whether `open_main` recreated and showed the window.
    pub app_window_reopens_from_tray: Option<bool>,
}

impl SmokeReport {
    /// Whether every screen showed its data and nothing failed (the app's exit code: 0 when yes).
    pub fn passed(&self) -> bool {
        !self.screens.is_empty() && self.screens.iter().all(|s| s.ok && s.landmarks > 0) && self.errors.is_empty()
    }
}

impl Notice {
    pub fn new(level: NoticeLevel, text: impl Into<String>) -> Self {
        Self {
            level,
            text: text.into(),
        }
    }
}

/// How a text reaches a session (§3.9): the hand-off (the text copied, the session opened in a visible terminal,
/// the owner pastes and presses Enter), or, only after the owner's answer to Q-A2 (D7), with Enter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SendRoute {
    #[default]
    Handoff,
    Enter,
}

/// What a hand-off to a session did (§3.6, §3.9): whether the text was copied and the session's terminal opened.
/// The app never presses Enter for the owner before D7, so `entered` is always false.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SendResult {
    /// The session's short ID.
    pub session: String,
    /// The length of the text handed over, in characters.
    pub chars: u32,
    pub route: SendRoute,
    pub copied: bool,
    pub terminal_opened: bool,
    pub entered: bool,
    /// When the session's transcript showed the text (D5b); absent until then.
    pub seen_at: Option<DateTime<Utc>>,
    /// What the owner does next, or why a step did not happen. Fixed text and the session's ID only.
    pub note: String,
}

/// What an act command did (§3.6): cancelled at the native confirm (nothing written, nothing handed over), or
/// recorded with the registry op's data, and what "act and tell" handed to the orchestrator. One schema per use:
/// `ActOutcomeOwnerAct`, `ActOutcomeAskAnswer`, `ActOutcomeQueueNote`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ActOutcome<T> {
    pub cancelled: bool,
    pub recorded: Option<T>,
    pub told: Option<SendResult>,
}

// By hand: nothing in the default needs `T: Default`.
impl<T> Default for ActOutcome<T> {
    fn default() -> Self {
        Self {
            cancelled: false,
            recorded: None,
            told: None,
        }
    }
}

impl<T> ActOutcome<T> {
    /// The owner pressed Cancel or closed the dialog.
    pub fn cancelled() -> Self {
        Self {
            cancelled: true,
            recorded: None,
            told: None,
        }
    }

    /// The op ran; `told` is the hand-off of "act and tell".
    pub fn recorded(value: T, told: Option<SendResult>) -> Self {
        Self {
            cancelled: false,
            recorded: Some(value),
            told,
        }
    }
}

impl SendResult {
    /// A hand-off to session `session` of `chars` characters, nothing done yet.
    pub fn to(session: &str, chars: usize) -> Self {
        Self {
            session: session.to_string(),
            chars: u32::try_from(chars).unwrap_or(u32::MAX),
            ..Self::default()
        }
    }
}

/// The folder being set up and its steps (§10.2, the setup flow of §11.3): one step is on screen at a time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AdoptView {
    pub folder: Option<FolderView>,
    pub steps: Vec<AdoptStep>,
    pub plan: Option<PlanView>,
    pub checks: Option<ChecksView>,
    pub busy: Option<String>,
    /// The step on screen, with its one primary button; `None` when no folder is being set up.
    pub current: Option<AdoptStepKind>,
    /// The owner language init's plan was read with (the launcher's choice by default).
    pub lang: OwnerLanguage,
    /// The folder is a project of this machine whose config loads: "Open project" is offered.
    pub ready: bool,
}

/// What the window shows (§11): the launcher, a setup flow, or one open project.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ModeWord {
    #[default]
    Launcher,
    Setup,
    Project,
}

/// `app_mode` and the `mode:changed` event: what the window shows, the open project, and the setup flow.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AppMode {
    pub mode: ModeWord,
    /// The open project's ID (project mode only).
    pub project: Option<String>,
    /// The setup flow (setup mode only).
    pub setup: Option<AdoptView>,
    /// Why a project named at launch did not open (a config error, a missing folder); empty otherwise.
    pub note: String,
}

/// A launcher row's state (§11.1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RowState {
    #[default]
    Ready,
    /// No `caster.toml`, not listed on this machine, or listed with `caster.toml` missing.
    NeedsSetup,
    /// `caster.toml` does not load; `detail` names the file and line.
    ConfigError,
    FolderMissing,
}

/// One project of the launcher: the user config's `[projects.*]` and the app's recent list. `key` is opaque; the
/// path is for reading only and never sent back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LauncherRow {
    pub key: String,
    pub name: String,
    /// The folder, shortened (`~` for the home folder), never with a `\\?\` prefix.
    pub shown: String,
    pub state: RowState,
    /// Why the row is not ready, in one line.
    pub detail: String,
    /// Listed in the user config (`[projects.<id>]`): removing it runs `caster uninstall --scope machine`.
    pub listed: bool,
}

/// `launcher_list` (§11.1): the project list and what the right column offers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LauncherView {
    pub version: String,
    pub caster_cli: Option<String>,
    /// Owner acts are on and a CLI was found: Create, Open, Remove and Delete are offered.
    pub acts: bool,
    /// Why they are not, in one line; empty when they are.
    pub note: String,
    pub lang: OwnerLanguage,
    pub projects: Vec<LauncherRow>,
    /// The user config file could not be read: its error, shown once.
    pub error: Option<CasterError>,
}

/// A picked folder. `shown` is display-only and is never an IPC argument.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct FolderView {
    pub name: String,
    pub shown: String,
    pub project: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AdoptStepKind {
    Git,
    #[default]
    Init,
    Setup,
    Checks,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StepState {
    #[default]
    Todo,
    Done,
    Skipped,
    Failed,
    Refused,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AdoptStep {
    pub step: AdoptStepKind,
    pub state: StepState,
    pub note: String,
    pub result: Option<StepResult>,
}

/// The fixed owner-language choices accepted by `caster init --lang`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OwnerLanguage {
    #[default]
    #[serde(rename = "en")]
    En,
    #[serde(rename = "pt-BR")]
    PtBr,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PlanView {
    pub step: String,
    pub preset: Option<String>,
    pub chained: Vec<String>,
    pub lfs: bool,
    pub files: Vec<PlanFile>,
    pub hidden_lines: u32,
    /// The plan in one line ("creates 17 files, changes 2"); the per-file diff sits behind "Show what changes".
    pub summary: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PlanFile {
    pub path: String,
    pub action: String,
    pub lines: Vec<DiffLine>,
    pub hidden_lines: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct DiffLine {
    pub kind: LineKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LineKind {
    Add,
    Del,
    #[default]
    Ctx,
    Hunk,
    Meta,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StepResult {
    pub ok: bool,
    pub txn: Option<String>,
    pub applied: Vec<String>,
    pub rolled_back: bool,
    pub error: Option<CasterError>,
    pub exit: Option<i32>,
    pub undo: bool,
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ChecksView {
    pub at: DateTime<Utc>,
    pub checks: Vec<CheckView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CheckView {
    pub check: caster_contracts::adopt::CheckResult,
    /// D8b's fix buttons; every other fix remains text.
    pub button: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StartWord {
    #[default]
    None,
    Starting,
    Running,
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StartState {
    pub state: StartWord,
    pub session: Option<String>,
    pub since: Option<DateTime<Utc>>,
    pub exit: Option<i32>,
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StartChanged {
    pub project: String,
    pub state: StartState,
}

/// An executor step that has a plan or a confirm (docs/design/app.md §10.8): `allow` adds `[executors.<N>]` to
/// `caster.toml`, `configure` its machine entry, `clone` its sandboxed clone, `install` the guard in its home.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ExecutorStepKind {
    #[default]
    Allow,
    Configure,
    Clone,
    Install,
}

/// A project's Executors section (§10.8): the registry read `executor.list` (its paths for reading only, never
/// sent back), the preset kinds not listed yet, and each listed executor's steps.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ExecutorsView {
    pub list: caster_contracts::exec::ExecutorList,
    /// The preset kinds "Add an executor…" offers.
    pub add: Vec<String>,
    pub steps: BTreeMap<String, ExecutorSteps>,
}

/// One executor's steps: the one offered now, its plan or last result, and its login and smoke.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ExecutorSteps {
    /// `allow`, `configure`, `clone`, `install`, `login` or `smoke`: the first step whose state does not hold.
    pub offered: Option<String>,
    pub plan: Option<PlanView>,
    pub last: Option<StepResult>,
    /// "logged in: yes or no", from `caster doctor --check EXE002` or the smoke; unknown until one ran.
    pub logged_in: Option<bool>,
    /// A login console the app opened is still open, and the app follows it.
    pub login_open: bool,
    pub smoke: Option<caster_contracts::exec::SmokeResult>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ExecutorsChanged {
    pub project: String,
    pub view: ExecutorsView,
}
