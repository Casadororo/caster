//! `methodology/rules.toml`, the single source of the rule matrix (architecture §15).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How hard a rule's enforcement is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Strength {
    /// A mechanism outside the agent's reach: merge refusal, git hook, sandbox, remote.
    Hard,
    /// A Claude Code hook, which depends on hooks firing.
    Soft,
    /// Prose only.
    #[default]
    Discipline,
}

/// Who may read a rule's text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Audience {
    /// Every agent, executors included: the AGENTS.md block, which must pass the leak lint.
    All,
    /// Claude Code agents only: the CLAUDE.md block, hidden from executors.
    #[default]
    Claude,
}

/// The prefixes `enforced_by` entries take, as `<prefix>:<name>`; `discipline` stands alone.
pub const ENFORCER_PREFIXES: &[&str] = &["hook", "cli", "git", "sandbox", "xtask"];

/// The `applies_to` value that means every role.
pub const ALL_ROLES: &str = "all";

/// One rule.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Rule {
    /// `R-<GROUP>-<nn>`, or `R-PROJ-*` for the project rules from config.
    pub id: String,
    pub tags: Vec<String>,
    pub text: String,
    pub why: String,
    pub strength: Strength,
    /// Role names (`ledger::Role`), or `all`.
    pub applies_to: Vec<String>,
    pub audience: Audience,
    /// `hook:<handler>`, `cli:<op>`, `git:<hook>`, `sandbox:<layer>`, `xtask:<check>` or `discipline`.
    pub enforced_by: Vec<String>,
    /// Test-name globs; a trailing `*` matches any suffix.
    pub tests: Vec<String>,
}

impl Rule {
    /// Whether a test function name matches one of this rule's test globs.
    pub fn matches_test(&self, name: &str) -> bool {
        self.tests.iter().any(|t| match t.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => name == t,
        })
    }

    /// Whether the rule applies to a role, by its serialised name.
    pub fn applies_to_role(&self, role: &str) -> bool {
        self.applies_to.iter().any(|r| r == ALL_ROLES || r == role)
    }
}

/// The whole file: `[[rule]]` tables.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RulesFile {
    pub rule: Vec<Rule>,
}

impl RulesFile {
    /// Parses `rules.toml`.
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// The rule with this ID.
    pub fn get(&self, id: &str) -> Option<&Rule> {
        self.rule.iter().find(|r| r.id == id)
    }
}
