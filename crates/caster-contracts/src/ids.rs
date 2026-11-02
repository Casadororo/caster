//! Slice IDs (architecture §3.2). The grammar that parses them lives in caster-core.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;

/// A parsed slice ID, for example `G2-S1` (track `G2`, step `S1`) or `D1` (track only).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SliceId {
    /// The ID as written.
    pub raw: String,
    pub track: String,
    pub step: Option<String>,
}

impl SliceId {
    pub fn new(raw: impl Into<String>, track: impl Into<String>, step: Option<String>) -> Self {
        Self {
            raw: raw.into(),
            track: track.into(),
            step,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }
}

impl fmt::Display for SliceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}
