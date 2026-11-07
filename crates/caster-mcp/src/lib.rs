//! caster-mcp: the MCP stdio server generated from the registry (architecture §7.13, §9): newline-delimited
//! JSON-RPC 2.0, hand-written, with no SDK and no async runtime.
//!
//! The signatures are frozen by the bootstrap; slice F8 implements the bodies (build plan §1.2).

use caster_contracts::CasterError;
use caster_op::{Ctx, McpFamily, Registry};
use serde_json::Value;
use std::io::{BufRead, Write};

/// How much of each schema the tool listing carries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SchemaProfile {
    /// Descriptions dropped from nested properties, no examples.
    #[default]
    Compact,
    Full,
}

impl SchemaProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            SchemaProfile::Compact => "compact",
            SchemaProfile::Full => "full",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "compact" => Some(SchemaProfile::Compact),
            "full" => Some(SchemaProfile::Full),
            _ => None,
        }
    }
}

/// `caster mcp serve --families F,… --schema compact|full`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServeOpts {
    pub families: Vec<McpFamily>,
    pub schema: SchemaProfile,
}

impl Default for ServeOpts {
    /// Every family except `admin`, compact schemas.
    fn default() -> Self {
        Self {
            families: McpFamily::DEFAULT.to_vec(),
            schema: SchemaProfile::default(),
        }
    }
}

/// Serves MCP over `r` and `w` until the input ends. Logs go to stderr only.
pub fn serve(
    _reg: &Registry,
    _ctx: Ctx,
    _opts: ServeOpts,
    _r: impl BufRead,
    _w: impl Write,
) -> Result<(), CasterError> {
    todo!("F8")
}

/// The `tools/list` result for these options, for budgets and docs.
pub fn tool_list(_reg: &Registry, _opts: &ServeOpts) -> Value {
    todo!("F8")
}
