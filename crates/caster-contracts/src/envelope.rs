//! The `--json` envelope every command prints (architecture §6.1).

use crate::error::CasterError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The envelope contract, `caster/<major>` (architecture §6.3).
pub const ENVELOPE: &str = "caster/1";

/// One envelope per command (or per item with `--format jsonl`). On success `data` is present and `error`
/// absent; on failure the reverse.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Envelope {
    pub contract: String,
    pub op: String,
    pub data_contract: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<CasterError>,
    pub warnings: Vec<Warning>,
    pub meta: Meta,
}

impl Envelope {
    /// A successful envelope carrying `data`.
    pub fn success(op: &str, data_contract: &str, data: Value, warnings: Vec<Warning>, meta: Meta) -> Self {
        Self {
            contract: ENVELOPE.into(),
            op: op.into(),
            data_contract: data_contract.into(),
            ok: true,
            data: Some(data),
            error: None,
            warnings,
            meta,
        }
    }

    /// A failed envelope carrying `error`.
    pub fn failure(op: &str, data_contract: &str, error: CasterError, meta: Meta) -> Self {
        Self {
            contract: ENVELOPE.into(),
            op: op.into(),
            data_contract: data_contract.into(),
            ok: false,
            data: None,
            error: Some(error),
            warnings: Vec::new(),
            meta,
        }
    }
}

/// Facts about the invocation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Meta {
    pub version: String,
    pub project: Option<String>,
    pub elapsed_ms: u64,
}

impl Meta {
    pub fn new(version: impl Into<String>, project: Option<String>, elapsed_ms: u64) -> Self {
        Self {
            version: version.into(),
            project,
            elapsed_ms,
        }
    }
}

/// A non-fatal finding, for example `W_STALE_WORKTREE`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Warning {
    pub code: String,
    pub message: String,
}

impl Warning {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}
