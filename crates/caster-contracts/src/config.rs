//! `caster.toml` (project process facts) and the user config (machine facts), with the defaults of
//! architecture §4.1 and §4.2. Loading, scope checks and presets live in caster-core.

use crate::economy::{BudgetCfg, CostWeights};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// The config schema a default config writes (`schema = 1`), and the only one the user config carries.
pub const CONFIG_SCHEMA: u32 = 1;

/// The schema a `caster.toml` needs once it sets `[specialists]` or `[proof]` ([`ProjectConfig::schema_needed`]):
/// a caster that reads only schema 1 refuses such a file instead of dropping those tables and the protection they
/// add (docs/design/specialists.md §9.1).
pub const SPECIALISTS_SCHEMA: u32 = 2;

/// The newest `caster.toml` schema this caster reads; a newer one fails with `CONFIG_SCHEMA_NEWER`.
pub const CONFIG_SCHEMA_MAX: u32 = SPECIALISTS_SCHEMA;

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// The committed `caster.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProjectConfig {
    pub schema: u32,
    pub project: ProjectSection,
    pub git: GitSection,
    pub guard: GuardSection,
    pub ids: IdsSection,
    pub commits: CommitsSection,
    pub paths: PathsSection,
    pub gate: GateSection,
    pub lane: LaneSection,
    pub brief: BriefSection,
    pub review: ReviewSection,
    pub merge: MergeSection,
    pub roles: RolesSection,
    pub owner: OwnerSection,
    pub owner_gates: Vec<OwnerGate>,
    pub orchestrator: OrchestratorSection,
    /// The engine (docs/design/engine.md §2, §6).
    pub engine: EngineSection,
    pub policy: PolicySection,
    pub measure: MeasureSection,
    /// The project's specialists, keyed by ID (docs/design/specialists.md §3.1). Needs schema 2.
    pub specialists: BTreeMap<String, SpecialistSection>,
    /// The instruments and proof jobs (docs/design/specialists.md §3.1, §7, §8). Needs schema 2 once any value
    /// differs from the default.
    pub proof: ProofSection,
    /// Question markers for `owner_language = "custom"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub questions: Option<QuestionsSection>,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            schema: CONFIG_SCHEMA,
            project: ProjectSection::default(),
            git: GitSection::default(),
            guard: GuardSection::default(),
            ids: IdsSection::default(),
            commits: CommitsSection::default(),
            paths: PathsSection::default(),
            gate: GateSection::default(),
            lane: LaneSection::default(),
            brief: BriefSection::default(),
            review: ReviewSection::default(),
            merge: MergeSection::default(),
            roles: RolesSection::default(),
            owner: OwnerSection::default(),
            owner_gates: Vec::new(),
            orchestrator: OrchestratorSection::default(),
            engine: EngineSection::default(),
            policy: PolicySection::default(),
            measure: MeasureSection::default(),
            specialists: BTreeMap::new(),
            proof: ProofSection::default(),
            questions: None,
        }
    }
}

impl ProjectConfig {
    /// The lowest schema that holds this config: [`SPECIALISTS_SCHEMA`] once it has a specialist or a `[proof]`
    /// value other than the default, else [`CONFIG_SCHEMA`].
    pub fn schema_needed(&self) -> u32 {
        if self.specialists.is_empty() && self.proof == ProofSection::default() {
            CONFIG_SCHEMA
        } else {
            SPECIALISTS_SCHEMA
        }
    }
}

/// `[project]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProjectSection {
    /// Key into the ops dir and the user config; `init` sets it to the repository directory's slug.
    pub id: String,
    pub name: String,
    /// Locale preset: `en`, `pt-BR`, or `custom` with a `[questions]` table.
    pub owner_language: String,
    pub milestone: String,
}

impl Default for ProjectSection {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            owner_language: "en".into(),
            milestone: String::new(),
        }
    }
}

/// How `push` knows the origin is private (architecture §8.3). In TOML: `"verify"`, `"attest"` or `false`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RequirePrivate {
    /// Check through the forge CLI, cached per remote URL for 24 hours.
    #[default]
    Verify,
    /// Rely on an `attest_private` owner act for the exact remote URL.
    Attest,
    /// No check, for public projects (`false`).
    Off,
}

impl Serialize for RequirePrivate {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Verify => s.serialize_str("verify"),
            Self::Attest => s.serialize_str("attest"),
            Self::Off => s.serialize_bool(false),
        }
    }
}

impl<'de> Deserialize<'de> for RequirePrivate {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Text(String),
        }
        match Raw::deserialize(d)? {
            Raw::Bool(false) => Ok(Self::Off),
            Raw::Text(t) if t == "verify" => Ok(Self::Verify),
            Raw::Text(t) if t == "attest" => Ok(Self::Attest),
            Raw::Text(t) if t == "false" => Ok(Self::Off),
            _ => Err(serde::de::Error::custom(
                r#"require_private must be "verify", "attest" or false"#,
            )),
        }
    }
}

impl JsonSchema for RequirePrivate {
    fn schema_name() -> Cow<'static, str> {
        "RequirePrivate".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "How push knows the origin is private: \"verify\", \"attest\" or false.",
            "oneOf": [{ "type": "string", "enum": ["verify", "attest"] }, { "const": false }]
        })
    }
}

/// The kind of a lane branch (architecture §3.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LaneKind {
    /// An Agent subagent in a worktree (`worktree-agent-*`).
    #[default]
    Agent,
    /// A Workflow lane (`worktree-wf_*`).
    Workflow,
}

/// A branch glob that recognises lane branches, with their kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneBranchGlob {
    pub glob: String,
    pub kind: LaneKind,
}

impl LaneBranchGlob {
    pub fn new(glob: impl Into<String>, kind: LaneKind) -> Self {
        Self {
            glob: glob.into(),
            kind,
        }
    }
}

/// `[git]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GitSection {
    /// The only push target.
    pub remote: String,
    /// Optional regex the remote URL must match.
    pub remote_url: String,
    pub require_private: RequirePrivate,
    pub integration_branch: String,
    /// "" means the main checkout.
    pub integration_worktree: String,
    pub protected: Vec<String>,
    pub push_refs: Vec<String>,
    pub hooks_path: String,
    /// Previous hook directories found by `init`, run after caster's hooks.
    pub hooks_chain: Vec<String>,
    pub lane_branch_globs: Vec<LaneBranchGlob>,
}

impl Default for GitSection {
    fn default() -> Self {
        Self {
            remote: "origin".into(),
            remote_url: String::new(),
            require_private: RequirePrivate::Verify,
            integration_branch: "main".into(),
            integration_worktree: String::new(),
            protected: strings(&["main", "release/*"]),
            push_refs: strings(&["main"]),
            hooks_path: ".caster/hooks".into(),
            hooks_chain: Vec::new(),
            lane_branch_globs: vec![
                LaneBranchGlob::new("worktree-agent-*", LaneKind::Agent),
                LaneBranchGlob::new("worktree-wf_*", LaneKind::Workflow),
                // The engine's lanes (engine §3.1).
                LaneBranchGlob::new("lane/*", LaneKind::Agent),
            ],
        }
    }
}

/// `[guard]`: paths no lane or fixer may change. `{paths.<key>}` expands to that path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GuardSection {
    pub protected_paths: Vec<String>,
}

impl Default for GuardSection {
    fn default() -> Self {
        Self {
            protected_paths: strings(&[
                "caster.toml",
                ".caster/**",
                ".claude/settings*.json",
                ".claude-plugin/**",
                ".github/workflows/**",
                ".gitattributes",
                ".gitmodules",
                "AGENTS.md",
                "CLAUDE.md",
                "{paths.briefs}/**",
                "{paths.plan}",
                "{paths.status}",
                "{paths.decisions}",
                "{paths.reviews}/**",
                // Every specialist's canon and proof, and the instruments' usual home (docs/design/specialists.md
                // §3.1): defaults, so the hooks' degraded mode, built from them, still protects these paths.
                "specialists/*/canon/**",
                "specialists/*/proof/**",
                "tools/proof/**",
            ]),
        }
    }
}

/// `[ids]`: the structural ID grammar (architecture §3.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct IdsSection {
    pub track: String,
    pub step: String,
    /// Must be non-empty.
    pub separator: String,
    pub step_required: bool,
    /// File key: `{id|lower}`, `{track}`, `{step}`, `{step|lower}`.
    pub review_key: String,
    /// Read study commits (`slices W3-W11`) as planned slices.
    pub legacy_studies: bool,
}

impl Default for IdsSection {
    fn default() -> Self {
        Self {
            track: "[A-Z]+[0-9]+".into(),
            step: "[A-Z][A-Z0-9]*".into(),
            separator: "-".into(),
            step_required: false,
            review_key: "{id|lower}".into(),
            legacy_studies: false,
        }
    }
}

/// `[commits]`: subject templates (architecture §3.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CommitsSection {
    pub brief: String,
    pub lane: String,
    pub merge: String,
    pub plan: String,
    pub owner: String,
    /// A bare `<ID>: ...` commit on the integration branch counts as merged.
    pub legacy_direct: bool,
}

impl Default for CommitsSection {
    fn default() -> Self {
        Self {
            brief: "Brief {ids}: {summary}".into(),
            lane: "{id}: {summary}".into(),
            merge: "{id} merged ({executor} {sha7}): {summary}".into(),
            plan: "Plan {track}: {summary}".into(),
            owner: "Owner {date}: {summary}".into(),
            legacy_direct: true,
        }
    }
}

/// `[paths]`. An `@ops/` prefix means the durable ops dir (architecture §5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PathsSection {
    pub briefs: String,
    pub plan: String,
    pub status: String,
    pub decisions: String,
    pub reviews: String,
    pub methodology: String,
    pub pipeline_log: String,
    pub questions: String,
    pub scratch: String,
}

impl Default for PathsSection {
    fn default() -> Self {
        Self {
            briefs: "docs/process/briefs".into(),
            plan: "docs/process/plan.toml".into(),
            status: "docs/process/STATUS.md".into(),
            decisions: "docs/process/DECISIONS.md".into(),
            reviews: "docs/process/reviews".into(),
            methodology: "docs/process/methodology.md".into(),
            pipeline_log: "docs/process/pipeline_log.md".into(),
            questions: "@ops/questions.md".into(),
            scratch: "build/{id}".into(),
        }
    }
}

/// `gate.verify`: one shell command, or a list of steps for the resumable foreground gate (architecture §8.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
#[non_exhaustive]
pub enum GateVerify {
    Command(String),
    Steps(Vec<String>),
}

impl Default for GateVerify {
    fn default() -> Self {
        Self::Command(String::new())
    }
}

impl GateVerify {
    /// The steps to run, in order; a single command is one step. Empty strings are skipped.
    pub fn steps(&self) -> Vec<&str> {
        match self {
            Self::Command(c) => vec![c.as_str()],
            Self::Steps(s) => s.iter().map(String::as_str).collect(),
        }
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect()
    }

    /// The one canonical verify string: the steps joined with ` && `, so the gate stops at the first failing step.
    /// Its digest keys `gate.log`; whoever runs, installs or checks the gate uses this string and no other.
    pub fn command(&self) -> String {
        self.steps().join(" && ")
    }

    /// True when no step is configured.
    pub fn is_empty(&self) -> bool {
        self.steps().is_empty()
    }
}

/// `[gate]`. `verify` and `fast` come from the preset; the minimal valid file sets `verify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GateSection {
    /// Any shell command, run by sh; or a list of steps.
    pub verify: GateVerify,
    /// Docs-only path; "" disables it.
    pub fast: String,
    pub fast_paths: Vec<String>,
    pub timeout_min: u32,
    /// Lanes use `gate run --detach` and `gate wait` above this median duration.
    pub detach_after_min: u32,
}

impl Default for GateSection {
    fn default() -> Self {
        Self {
            verify: GateVerify::default(),
            fast: String::new(),
            fast_paths: strings(&["**/*.md", "docs/**"]),
            timeout_min: 30,
            detach_after_min: 8,
        }
    }
}

/// `[lane]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneSection {
    /// Commands for a fresh worktree, timed per step.
    pub setup: Vec<String>,
    /// Immutable, content-addressed caches only: hard-linked file by file.
    pub link_dirs: Vec<String>,
    /// Caches written in place: copied (reflink when possible).
    pub copy_dirs: Vec<String>,
    pub report_max_lines: u32,
    pub stall_min: u32,
    pub max_parallel: u32,
}

impl Default for LaneSection {
    fn default() -> Self {
        Self {
            setup: Vec::new(),
            link_dirs: Vec::new(),
            copy_dirs: Vec::new(),
            report_max_lines: 10,
            stall_min: 20,
            max_parallel: 4,
        }
    }
}

/// `[brief]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BriefSection {
    pub max_words: u32,
    pub sections: Vec<String>,
    pub require_entry_point_test: bool,
}

impl Default for BriefSection {
    fn default() -> Self {
        Self {
            max_words: 400,
            sections: strings(&[
                "Goal",
                "Inputs",
                "Behaviours",
                "Code map",
                "Acceptance",
                "Out of scope",
                "Coordination",
                "Stop rule",
                "Effort",
            ]),
            require_entry_point_test: true,
        }
    }
}

/// `[review]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewSection {
    pub lenses: Vec<String>,
    pub scale: u32,
    pub max_findings: u32,
    pub commit_rendered: bool,
    /// Commands reviewers may run, besides `gate.verify` and `gate.fast`.
    pub test_commands: Vec<String>,
}

impl Default for ReviewSection {
    fn default() -> Self {
        Self {
            lenses: strings(&[
                "correctness",
                "tests",
                "architecture",
                "blast radius",
                "security",
                "docs/scope",
            ]),
            scale: 10,
            max_findings: 12,
            commit_rendered: true,
            test_commands: Vec::new(),
        }
    }
}

/// `[merge]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergeSection {
    /// Run twice; the second run must leave no diff.
    pub regen: String,
    pub rerun_acceptance: bool,
}

impl Default for MergeSection {
    fn default() -> Self {
        Self {
            regen: String::new(),
            rerun_acceptance: true,
        }
    }
}

/// The model of one role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RoleModel {
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The model to escalate to (the merger on conflict).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub escalate: Option<String>,
    /// The most turns of one headless step of this role (`--max-turns`, engine §4.3).
    #[schemars(range(min = 1))]
    pub max_turns: u32,
    /// The minutes one headless step of this role may run before its process tree is killed (engine §4.3).
    #[schemars(range(min = 1))]
    pub timeout_min: u32,
}

impl Default for RoleModel {
    fn default() -> Self {
        Self::new("", None)
    }
}

impl RoleModel {
    pub fn new(model: &str, effort: Option<&str>) -> Self {
        Self {
            model: model.into(),
            effort: effort.map(Into::into),
            escalate: None,
            max_turns: 60,
            timeout_min: 30,
        }
    }
}

/// `[roles]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RolesSection {
    pub orchestrator: RoleModel,
    pub lane: RoleModel,
    pub fixer: RoleModel,
    pub reviewer: RoleModel,
    pub brief_writer: RoleModel,
    pub merger: RoleModel,
    pub scribe: RoleModel,
    pub digest: RoleModel,
    /// The engine's plan step (engine §3.2, E3).
    pub planner: RoleModel,
    /// The engine's decide step (engine §3.2, E3).
    pub decider: RoleModel,
}

/// One `[roles.<role>]` table as written: every key may be omitted.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RoleModelDef {
    model: Option<String>,
    effort: Option<String>,
    escalate: Option<String>,
    max_turns: Option<u32>,
    timeout_min: Option<u32>,
}

impl RoleModelDef {
    /// The role over its default: omitted limits keep the default limits; a table without `model` keeps the
    /// default model with its effort and escalation unless it sets them; a table naming a model takes only the
    /// effort and escalation it gives (they belong to the model chosen).
    fn into_model(self, default: &RoleModel) -> RoleModel {
        let own_model = self.model.is_some();
        let keep = |given: Option<String>, default: &Option<String>| {
            if own_model {
                given
            } else {
                given.or_else(|| default.clone())
            }
        };
        RoleModel {
            effort: keep(self.effort, &default.effort),
            escalate: keep(self.escalate, &default.escalate),
            model: self.model.unwrap_or_else(|| default.model.clone()),
            max_turns: self.max_turns.unwrap_or(default.max_turns),
            timeout_min: self.timeout_min.unwrap_or(default.timeout_min),
        }
    }
}

/// `[roles]` as written: an omitted role is `None` and keeps [`RolesSection::default`]'s.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RolesSectionDef {
    orchestrator: Option<RoleModelDef>,
    lane: Option<RoleModelDef>,
    fixer: Option<RoleModelDef>,
    reviewer: Option<RoleModelDef>,
    brief_writer: Option<RoleModelDef>,
    merger: Option<RoleModelDef>,
    scribe: Option<RoleModelDef>,
    digest: Option<RoleModelDef>,
    planner: Option<RoleModelDef>,
    decider: Option<RoleModelDef>,
}

impl<'de> Deserialize<'de> for RolesSection {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = RolesSectionDef::deserialize(d)?;
        let default = RolesSection::default();
        let role = |given: Option<RoleModelDef>, default: RoleModel| match given {
            Some(d) => d.into_model(&default),
            None => default,
        };
        Ok(Self {
            orchestrator: role(raw.orchestrator, default.orchestrator),
            lane: role(raw.lane, default.lane),
            fixer: role(raw.fixer, default.fixer),
            reviewer: role(raw.reviewer, default.reviewer),
            brief_writer: role(raw.brief_writer, default.brief_writer),
            merger: role(raw.merger, default.merger),
            scribe: role(raw.scribe, default.scribe),
            digest: role(raw.digest, default.digest),
            planner: role(raw.planner, default.planner),
            decider: role(raw.decider, default.decider),
        })
    }
}

impl Default for RolesSection {
    fn default() -> Self {
        let mut merger = RoleModel::new("sonnet", None);
        merger.escalate = Some("opus".into());
        let mut lane = RoleModel::new("opus", Some("high"));
        lane.max_turns = 200;
        lane.timeout_min = 120;
        // An engine fix step merges, fixes and passes the gate through `lane commit` (E3).
        let mut fixer = RoleModel::new("opus", Some("medium"));
        fixer.max_turns = 120;
        fixer.timeout_min = 60;
        Self {
            orchestrator: RoleModel::new("opus", Some("high")),
            lane,
            fixer,
            reviewer: RoleModel::new("sonnet", None),
            brief_writer: RoleModel::new("sonnet", None),
            merger,
            scribe: RoleModel::new("haiku", None),
            digest: RoleModel::new("haiku", None),
            planner: RoleModel::new("sonnet", None),
            decider: RoleModel::new("sonnet", None),
        }
    }
}

/// `[owner]`: words added to the locale's, the roles a hold blocks, and how the owner's requests to specialists
/// wait (docs/design/specialists.md §2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct OwnerSection {
    pub go_words: Vec<String>,
    pub hold_words: Vec<String>,
    pub hold_blocks: Vec<String>,
    /// Seconds a request waits before intake, so a misfire costs one cancel.
    pub request_grace_s: u32,
    /// A quote of more tasks than this waits for the owner's go.
    pub quote_hold_over: u32,
    /// Whether the owner may ask a specialist by name in their own Claude Code session (`<Name>, <text>`, and
    /// `cancela R12`). Off by default: turn it on once a blocked prompt is confirmed to stay from the model and the
    /// session's entrypoint to be `cli` on the machine (specialists §13, U1 and F-ENTRY); the terminal and the app
    /// work regardless.
    pub vocative: bool,
    /// Days without an owner act after which the owner counts as away.
    pub away_after_days: u32,
}

impl Default for OwnerSection {
    fn default() -> Self {
        Self {
            go_words: Vec::new(),
            hold_words: Vec::new(),
            hold_blocks: strings(&["lane", "brief-writer"]),
            request_grace_s: 60,
            quote_hold_over: 15,
            vocative: false,
            away_after_days: 3,
        }
    }
}

/// `[[owner_gates]]`: a gate the owner signs off, covering slice ID globs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct OwnerGate {
    pub name: String,
    pub covers: Vec<String>,
}

/// The orchestrator context guard mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ContextGuard {
    #[default]
    Deny,
    Warn,
    Off,
}

/// `[orchestrator]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct OrchestratorSection {
    pub context_guard: ContextGuard,
    pub max_read_lines: u32,
    /// An older `snapshot.json` is recomputed before a launch check.
    pub snapshot_max_age_min: u32,
}

impl Default for OrchestratorSection {
    fn default() -> Self {
        Self {
            context_guard: ContextGuard::Deny,
            max_read_lines: 200,
            snapshot_max_age_min: 10,
        }
    }
}

/// `[engine]` (docs/design/engine.md §2, §6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineSection {
    /// The most agent steps (`claude -p` sessions) running at once.
    #[schemars(range(min = 1))]
    pub max_agents: u32,
    /// Where the engine makes the lanes' worktrees, relative to the main checkout; `{project}` is the project ID.
    pub worktrees: String,
    /// How an agent step's session authenticates (engine §4.2).
    pub claude_auth: ClaudeAuth,
    /// `CARGO_BUILD_JOBS` of an agent step (engine §4.2).
    #[schemars(range(min = 1))]
    pub cargo_jobs: u32,
}

impl Default for EngineSection {
    fn default() -> Self {
        Self {
            max_agents: 2,
            worktrees: "../{project}-lanes".into(),
            claude_auth: ClaudeAuth::Subscription,
            cargo_jobs: 2,
        }
    }
}

/// `[engine] claude_auth`: what an agent step's `claude` authenticates with (engine §4.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ClaudeAuth {
    /// The owner's subscription: the step loses `ANTHROPIC_API_KEY` and `ANTHROPIC_AUTH_TOKEN`.
    #[default]
    Subscription,
    /// The step keeps the API credentials of the engine's environment.
    Inherit,
}

/// A project-specific Bash rule (`R-PROJ-*`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct DenyBashRule {
    /// A regex over the command.
    pub pattern: String,
    /// A regex that, when it matches too, lets the command pass.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unless: Option<String>,
    pub reason: String,
}

/// `[policy]`: added to the built-in rules (architecture §11).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PolicySection {
    pub deny_bash: Vec<DenyBashRule>,
    /// Extra globs never readable by agents.
    pub secret_paths: Vec<String>,
}

/// `[measure]`: how `measure timeline` names the waits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MeasureSection {
    /// Regular expression over a wait's detail -> category name, tried in sorted order of pattern. Empty by default:
    /// the provider's built-in categories apply.
    pub categories: BTreeMap<String, String>,
}

/// `[specialists.<id>]`: one specialist of the project's team (docs/design/specialists.md §3.1). The ID is the
/// table's key, and its directory is `specialists/<id>/`, whose `canon/` and `proof/` are always protected.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SpecialistSection {
    /// The display name the owner calls it by.
    pub name: String,
    /// What it covers, in one sentence.
    pub scope: String,
    /// The slice ID globs of its tracks.
    pub slices: Vec<String>,
    /// Its charter slice, `<TRACK>0`.
    pub charter: String,
    /// The path globs it owns; none for a review-only specialist.
    pub owns: Vec<String>,
    /// The lenses its slices' reviews score.
    pub lenses: Vec<String>,
    /// The files it produces for other specialists.
    pub produces: Vec<ProducedPath>,
    /// Its classes of deliverable, by name.
    pub classes: BTreeMap<String, SpecialistClass>,
    /// The model its steps of an engine role run on (`models.<role>`), over `[roles.<role>]`'s.
    pub models: BTreeMap<String, String>,
    /// The most of its lanes running at once.
    #[schemars(range(min = 1))]
    pub max_parallel: u32,
    /// A retired specialist: it starts nothing, and its items keep guarding.
    pub paused: bool,
}

impl Default for SpecialistSection {
    fn default() -> Self {
        Self {
            name: String::new(),
            scope: String::new(),
            slices: Vec::new(),
            charter: String::new(),
            owns: Vec::new(),
            lenses: Vec::new(),
            produces: Vec::new(),
            classes: BTreeMap::new(),
            models: BTreeMap::new(),
            max_parallel: 1,
            paused: false,
        }
    }
}

/// `[specialists.<id>.classes] <class> = { ... }`: a class of deliverable (docs/design/specialists.md §2, §3.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SpecialistClass {
    /// Every deliverable of the class reaches the owner: its quality only the owner can judge.
    pub taste: bool,
    /// For a verifiable class, the share of its deliverables the owner spot-checks, from 0.05 to 1.
    pub sample: f64,
    /// The path globs of its deliverables, inside the specialist's `owns`.
    pub paths: Vec<String>,
}

impl Default for SpecialistClass {
    fn default() -> Self {
        Self {
            taste: false,
            sample: 1.0,
            paths: Vec::new(),
        }
    }
}

/// One entry of `[specialists.<id>] produces`: a path the specialist writes for others.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProducedPath {
    /// A path glob.
    pub path: String,
    /// The specialists it is for, by ID.
    pub to: Vec<String>,
}

/// `[proof]`: the project's instruments and proof jobs (docs/design/specialists.md §3.1, §7, §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProofSection {
    /// Path globs of the programs that judge deliverables: always protected, whatever `guard.protected_paths` says.
    pub instrument_paths: Vec<String>,
    /// The night window quiet items run in, `HH:MM-HH:MM` local time; "" runs none.
    pub night: String,
    /// Cache directories a proof tree keeps between jobs.
    pub keep_caches: Vec<String>,
    /// Path globs a proof tree's sparse checkout leaves out.
    pub unmeasured: Vec<String>,
    /// `KEY=VALUE` variables added to a proof job's cleared environment.
    pub env: Vec<String>,
    /// Commands whose output every receipt records.
    pub fingerprint: Vec<String>,
    /// The largest evidence one item may leave, in MB.
    #[schemars(range(min = 1))]
    pub evidence_cap_mb: u32,
    /// The days a merged slice's evidence is kept.
    pub evidence_keep_days: u32,
    /// The most proof jobs running at once.
    #[schemars(range(min = 1))]
    pub max_jobs: u32,
}

impl Default for ProofSection {
    fn default() -> Self {
        Self {
            instrument_paths: Vec::new(),
            night: String::new(),
            keep_caches: Vec::new(),
            unmeasured: Vec::new(),
            env: Vec::new(),
            fingerprint: Vec::new(),
            evidence_cap_mb: 64,
            evidence_keep_days: 90,
            max_jobs: 1,
        }
    }
}

/// `[questions]`: custom question markers, for `owner_language = "custom"`. Unset keys keep the `en` marker.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct QuestionsSection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocks: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

/// The user config, `<config_dir>/caster/config.toml`. It holds locations and measurements, never secrets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct UserConfig {
    pub schema: u32,
    pub claude: ClaudeSection,
    pub ops: OpsSection,
    /// Project entries written by `setup`, keyed by project ID.
    pub projects: BTreeMap<String, UserProject>,
    /// Budget settings per provider (`[budget.claude]`).
    pub budget: BTreeMap<String, BudgetCfg>,
    /// `cost_eq` weights per model family (`[cost_weights.default]`, `[cost_weights.opus]` ...).
    pub cost_weights: BTreeMap<String, CostWeights>,
    pub quota: QuotaSection,
}

impl Default for UserConfig {
    fn default() -> Self {
        Self {
            schema: CONFIG_SCHEMA,
            claude: ClaudeSection::default(),
            ops: OpsSection::default(),
            projects: BTreeMap::new(),
            budget: BTreeMap::from([("claude".to_string(), BudgetCfg::default())]),
            cost_weights: BTreeMap::from([("default".to_string(), CostWeights::default())]),
            quota: QuotaSection::default(),
        }
    }
}

/// `[claude]` in the user config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ClaudeSection {
    /// "" means `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
    pub home: String,
    pub cli: String,
    /// A plugin directory every engine step loads with `--plugin-dir`, its start and its resumes (engine §4.1): an
    /// absolute path, `~` expanded, outside the project's checkouts. "" means none: steps use the plugins
    /// installed in Claude Code. A machine fact only the user config sets: a project's or a lane's `caster.toml`
    /// with `[claude]` is refused (`CONFIG_SCOPE`), so no lane chooses what every step loads.
    pub plugin_dir: String,
}

impl Default for ClaudeSection {
    fn default() -> Self {
        Self {
            home: String::new(),
            cli: "claude".into(),
            plugin_dir: String::new(),
        }
    }
}

/// `[ops]` in the user config.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct OpsSection {
    /// "" means `<data_local_dir>/caster/ops`.
    pub root: String,
}

/// `[projects.<id>]` in the user config (machine facts only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct UserProject {
    /// Lets the app and doctor find the repository from anywhere.
    pub repo: String,
    /// `auto`, or a job name or short ID.
    pub orchestrator: String,
}

impl Default for UserProject {
    fn default() -> Self {
        Self {
            repo: String::new(),
            orchestrator: "auto".into(),
        }
    }
}

/// `[quota]` in the user config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct QuotaSection {
    pub claude: bool,
    pub refresh_secs: u64,
}

impl Default for QuotaSection {
    fn default() -> Self {
        Self {
            claude: true,
            refresh_secs: 300,
        }
    }
}

/// Which config file owns a key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ConfigFile {
    #[default]
    Project,
    User,
}

/// The severity of a config finding.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FindingLevel {
    #[default]
    Error,
    Warn,
    Info,
}

/// One finding of config validation or scope checking (`CFG` IDs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ConfigFinding {
    /// The check ID, for example `CFG002`.
    pub id: String,
    /// The dotted key the finding is about, for example `ids.track`.
    pub key: String,
    pub level: FindingLevel,
    pub message: String,
    /// The file that owns the key, when the finding is a scope error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<ConfigFile>,
}

/// `config explain <key>`: the owning file, the default and the documentation (`caster.config.explain/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct KeyDoc {
    pub key: String,
    pub file: ConfigFile,
    pub default: Value,
    pub doc: String,
}
