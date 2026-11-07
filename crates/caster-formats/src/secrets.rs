//! The secret lint (architecture §6.6): private-key blocks, common provider token prefixes, bearer and basic auth
//! headers, and long high-entropy strings next to `token`, `key`, `secret` or `password`. A hit names the
//! pattern class and the line, never the value.

use caster_contracts::CasterError;
use serde::Serialize;

/// One secret found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[non_exhaustive]
pub struct SecretHit {
    /// The pattern class, for example `private key` or `bearer token`.
    pub class: &'static str,
    /// The 1-based line.
    pub line: u32,
}

impl SecretHit {
    pub fn new(class: &'static str, line: u32) -> Self {
        Self { class, line }
    }
}

pub fn scan(_text: &str) -> Vec<SecretHit> {
    todo!("F3")
}

/// `SECRET_DETECTED`, naming the first hit's class, on any hit.
pub fn guard(_text: &str) -> Result<(), CasterError> {
    todo!("F3")
}
