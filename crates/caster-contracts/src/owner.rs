//! Owner questions, decisions, owner acts and queue notes (architecture §6.6, §8.2).

use crate::ledger::OwnerAct;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One option of a question, `(a) ...`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct QuestionOption {
    pub key: String,
    pub text: String,
    /// Marked as the recommendation.
    pub recommended: bool,
}

/// One question of `questions.md`. It is open while its answer line is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Question {
    pub n: u32,
    /// The unnumbered group heading, for example "A. Blocks the milestone".
    pub group: String,
    pub title: String,
    pub question: String,
    pub context: String,
    pub options: Vec<QuestionOption>,
    pub default: Option<String>,
    pub blocks: Vec<String>,
    pub source: Option<String>,
    pub answer: Option<String>,
    /// The engine step that asked it (`<date>-<seq>-<kind>-<slice>`), taken from the registration of the session whose
    /// MCP server asked and from the engine's record of the running step (engine §7), never from the asker's
    /// arguments or texts; absent for a question asked any other way (by the owner, from a shell, outside the
    /// engine).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

impl Question {
    pub fn is_open(&self) -> bool {
        self.answer.as_deref().is_none_or(|a| a.trim().is_empty())
    }
}

/// A question to add.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct NewQuestion {
    pub group: String,
    pub title: String,
    pub question: String,
    pub context: String,
    pub options: Vec<QuestionOption>,
    pub default: Option<String>,
    pub blocks: Vec<String>,
    pub source: Option<String>,
    /// The engine step that asks it: set by the MCP server's `ask add` from the session's registration and the
    /// engine's running record, never by the asker.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

/// One entry of the append-only `DECISIONS.md`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct DecisionEntry {
    /// `yyyy-mm-dd`.
    pub date: String,
    /// The question it answers, when it came from one.
    pub question: Option<u32>,
    pub title: String,
    /// The chosen option key, when there is one.
    pub choice: Option<String>,
    pub text: String,
    /// For example "owner prompt (session 1a2b...)".
    pub source: String,
    pub affects: Vec<String>,
}

/// One line of `STATUS.md`, written at merge.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StatusEntry {
    pub date: String,
    pub id: String,
    pub executor: String,
    pub sha7: String,
    pub summary: String,
    /// For example `47/60`.
    pub review_score: Option<String>,
    pub fixed: u32,
    pub later: u32,
}

/// `ask add` (`caster.ask.add/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AskAdd {
    pub n: u32,
    pub group: String,
    pub path: String,
}

/// `ask list` (`caster.ask.list/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AskList {
    pub questions: Vec<Question>,
    pub open: u32,
    pub next_cursor: Option<String>,
}

/// `ask answer` (`caster.ask.answer/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AskAnswer {
    pub n: u32,
    pub act: OwnerAct,
    pub recorded: bool,
}

/// `ask release` (`caster.ask.release/1`): the owner act that resumes the engine's waiting steps now (engine §7).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AskRelease {
    pub act: OwnerAct,
    pub recorded: bool,
    /// The steps waiting on the owner when the act was recorded: the engine resumes them at its next tick, each
    /// unanswered question with its default, or named as unanswered when it has none.
    pub steps: Vec<String>,
}

/// `ask board` (`caster.ask.board/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AskBoard {
    pub open: u32,
    /// The HTML file written with `--html`.
    pub html: Option<String>,
}

/// `decision add` (`caster.decision.add/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct DecisionAdd {
    pub entry: DecisionEntry,
    pub path: String,
}

/// `decision list` (`caster.decision.list/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct DecisionList {
    pub entries: Vec<DecisionEntry>,
}

/// `hold`, `go`, `signoff`, `allow-protected` and `attest-private` (`caster.owner.act/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct OwnerActOutput {
    pub act: OwnerAct,
    pub recorded: bool,
}

/// `charter open` (`caster.charter.open/1`): the owner act, and the charter slice it opened in the plan
/// (docs/design/specialists.md §9.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CharterOpenOutput {
    pub act: OwnerAct,
    /// Whether the act, its `charter.opened` record and the plan entry were written (false under `--plan`).
    pub recorded: bool,
    /// The charter slice the act opened, `<TRACK>0-S<n>`.
    pub slice: crate::flow::PlannedSlice,
    pub plan_path: String,
    /// With `--commit`: the plan commit's subject (also under `--plan`) and SHA.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subject: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha: String,
}

/// `queue note` (`caster.queue.note/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct QueueNote {
    pub date: String,
    /// The line written, `- 14:05 <text>`.
    pub line: String,
    pub path: String,
}

/// `queue show` (`caster.queue.show/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct QueueShow {
    pub date: String,
    pub notes: Vec<String>,
}
