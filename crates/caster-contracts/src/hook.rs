//! Claude Code hook input and output (architecture §10.4). Input parsing is lenient: unknown keys are kept in
//! `extra`, missing keys take defaults.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A hook handler of `caster hook <handler>`, with the Claude Code event it serves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum HookEvent {
    #[default]
    SessionStart,
    UserPrompt,
    PreToolUse,
    PostCommit,
    SubagentStart,
    SubagentStop,
    StopFailure,
    PreCompact,
}

impl HookEvent {
    pub const ALL: &'static [HookEvent] = &[
        Self::SessionStart,
        Self::UserPrompt,
        Self::PreToolUse,
        Self::PostCommit,
        Self::SubagentStart,
        Self::SubagentStop,
        Self::StopFailure,
        Self::PreCompact,
    ];

    /// The handler name used on the command line, for example `pre-tool-use`.
    pub fn handler(self) -> &'static str {
        match self {
            Self::SessionStart => "session-start",
            Self::UserPrompt => "user-prompt",
            Self::PreToolUse => "pre-tool-use",
            Self::PostCommit => "post-commit",
            Self::SubagentStart => "subagent-start",
            Self::SubagentStop => "subagent-stop",
            Self::StopFailure => "stop-failure",
            Self::PreCompact => "pre-compact",
        }
    }

    /// The Claude Code event name, for example `PreToolUse`.
    pub fn event_name(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::UserPrompt => "UserPromptSubmit",
            Self::PreToolUse => "PreToolUse",
            Self::PostCommit => "PostToolUse",
            Self::SubagentStart => "SubagentStart",
            Self::SubagentStop => "SubagentStop",
            Self::StopFailure => "StopFailure",
            Self::PreCompact => "PreCompact",
        }
    }

    /// Looks a handler up by its command-line name.
    pub fn from_handler(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|e| e.handler() == name)
    }
}

/// What Claude Code sends a hook on stdin. Every field is optional in practice; unknown keys land in `extra`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct HookInput {
    pub session_id: String,
    pub transcript_path: Option<String>,
    pub cwd: Option<String>,
    pub permission_mode: Option<String>,
    pub hook_event_name: String,
    /// SessionStart: `startup`, `resume`, `compact` or `clear`.
    pub source: Option<String>,
    /// UserPromptSubmit.
    pub prompt: Option<String>,
    pub tool_name: Option<String>,
    pub tool_input: Option<Value>,
    pub tool_response: Option<Value>,
    pub tool_use_id: Option<String>,
    /// Present for subagents.
    pub agent_id: Option<String>,
    pub agent_type: Option<String>,
    pub agent_transcript_path: Option<String>,
    /// SubagentStop.
    pub last_assistant_message: Option<String>,
    pub stop_hook_active: bool,
    /// PreCompact: `manual` or `auto`.
    pub trigger: Option<String>,
    /// StopFailure.
    pub error: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A permission decision for PreToolUse. The default is the fail-closed one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PermissionDecision {
    Allow,
    #[default]
    Deny,
    Ask,
}

/// The only top-level `decision` value (`"block"`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum BlockDecision {
    #[default]
    Block,
}

/// `hookSpecificOutput`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
#[non_exhaustive]
pub struct HookSpecificOutput {
    pub hook_event_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_decision: Option<PermissionDecision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_decision_reason: Option<String>,
    /// Facts only: states, counts and IDs, never instructions (architecture §10.4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_context: Option<String>,
}

/// What a hook prints on stdout. An empty output serialises as `{}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
#[non_exhaustive]
pub struct HookOutput {
    #[serde(rename = "continue", skip_serializing_if = "Option::is_none")]
    pub continue_: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suppress_output: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<BlockDecision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook_specific_output: Option<HookSpecificOutput>,
}

impl HookOutput {
    /// Output that only adds a `systemMessage`.
    pub fn system_message(message: impl Into<String>) -> Self {
        Self {
            system_message: Some(message.into()),
            ..Self::default()
        }
    }

    /// `additionalContext` for an event.
    pub fn context(event: HookEvent, text: impl Into<String>) -> Self {
        Self {
            hook_specific_output: Some(HookSpecificOutput {
                hook_event_name: event.event_name().into(),
                additional_context: Some(text.into()),
                ..HookSpecificOutput::default()
            }),
            ..Self::default()
        }
    }

    /// `decision: block` with a reason (PostToolUse, SubagentStop).
    pub fn block(reason: impl Into<String>) -> Self {
        Self {
            decision: Some(BlockDecision::Block),
            reason: Some(reason.into()),
            ..Self::default()
        }
    }
}

/// A PreToolUse answer. Corrections are denials whose reason carries the exact command to use; there is no
/// `updatedInput` (architecture §10.4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PreToolUseOutput {
    pub decision: PermissionDecision,
    /// `R-xxx: <reason>. Use: <command>` for a denial.
    pub reason: Option<String>,
    pub additional_context: Option<String>,
    pub system_message: Option<String>,
}

impl PreToolUseOutput {
    pub fn allow() -> Self {
        Self {
            decision: PermissionDecision::Allow,
            ..Self::default()
        }
    }

    pub fn deny(reason: impl Into<String>) -> Self {
        Self {
            decision: PermissionDecision::Deny,
            reason: Some(reason.into()),
            ..Self::default()
        }
    }

    pub fn ask(reason: impl Into<String>) -> Self {
        Self {
            decision: PermissionDecision::Ask,
            reason: Some(reason.into()),
            ..Self::default()
        }
    }
}

impl From<PreToolUseOutput> for HookOutput {
    fn from(p: PreToolUseOutput) -> Self {
        HookOutput {
            system_message: p.system_message,
            hook_specific_output: Some(HookSpecificOutput {
                hook_event_name: HookEvent::PreToolUse.event_name().into(),
                permission_decision: Some(p.decision),
                permission_decision_reason: p.reason,
                additional_context: p.additional_context,
            }),
            ..HookOutput::default()
        }
    }
}
