//! Outputs of the `config`, `schema`, `report` and `version` ops.

use crate::adopt::{TxnPlan, TxnResult};
use crate::config::{ConfigFinding, ProjectConfig, UserConfig};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `config show` (`caster.config.show/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ConfigShow {
    pub project: Option<ProjectConfig>,
    pub user: UserConfig,
    /// True with `--effective`: defaults, presets and overrides applied.
    pub effective: bool,
    pub project_file: Option<String>,
    pub user_file: Option<String>,
}

/// `config get` (`caster.config.get/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ConfigGet {
    pub key: String,
    pub value: Value,
    /// Where the value came from: `flag`, `env`, `user`, `project` or `default`.
    pub source: String,
}

/// `config validate` (`caster.config.validate/1`). Exit 10 on findings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ConfigValidate {
    pub findings: Vec<ConfigFinding>,
    pub ok: bool,
}

/// `config paths` (`caster.config.paths/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ConfigPaths {
    pub root: Option<String>,
    pub main_root: Option<String>,
    pub project_file: Option<String>,
    pub user_file: Option<String>,
    pub ops_dir: Option<String>,
    pub data_dir: Option<String>,
    pub hooks_dir: Option<String>,
}

/// `config migrate` (`caster.config.migrate/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ConfigMigrate {
    pub from_schema: u32,
    pub to_schema: u32,
    pub plan: TxnPlan,
    pub result: Option<TxnResult>,
}

/// `schema list` (`caster.schema.list/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SchemaList {
    pub contracts: Vec<String>,
}

/// `schema show` (`caster.schema.show/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SchemaShow {
    pub name: String,
    pub schema: Value,
}

/// `schema dump` (`caster.schema.dump/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SchemaDump {
    pub dir: String,
    pub written: Vec<String>,
}

/// `report` (`caster.report/1`): a redacted bundle, never credentials or transcripts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReportOutput {
    pub path: String,
    pub included: Vec<String>,
    pub redactions: u32,
}

/// `version` (`caster.version/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct VersionOutput {
    pub version: String,
    /// The envelope contract, `caster/1`.
    pub contract: String,
    pub target: String,
    pub commit: Option<String>,
    /// The plugin's embedded tree hash.
    pub plugin_tree: Option<String>,
}

/// `--help` under `--json` (`caster.help/1`): an adapter-level output, not a registry op.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct HelpOutput {
    /// The command, as typed: `caster slice list`.
    pub command: String,
    /// The help text clap renders.
    pub text: String,
}

/// `completions <shell>` under `--json` (`caster.completions/1`): an adapter-level output, not a registry op.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CompletionsOutput {
    pub shell: String,
    pub script: String,
}
