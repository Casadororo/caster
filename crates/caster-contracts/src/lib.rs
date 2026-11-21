//! caster-contracts: the shared data contracts of caster (architecture §6, §7.1).
//!
//! Everything here is plain data with serde and JSON Schema derives. The types are built to grow: every public
//! struct derives `Default`, carries `#[serde(default)]` and `#[non_exhaustive]`, and every public enum is
//! `#[non_exhaustive]`. Other crates construct a struct with `Default::default()` and field assignment (or a
//! constructor from this crate) and give every match on an enum a wildcard arm, so an additive change here
//! never breaks them.

pub mod adopt;
pub mod config;
pub mod economy;
pub mod engine;
pub mod envelope;
pub mod error;
pub mod exec;
pub mod flow;
pub mod hook;
pub mod ids;
pub mod input;
pub mod ledger;
pub mod locale;
pub mod measure;
pub mod meta;
pub mod owner;
pub mod report;
pub mod review;
pub mod rules;
pub mod schema;
pub mod secret;
pub mod session;
pub mod state;

pub use envelope::{ENVELOPE, Envelope, Meta, WARNING_CODES, Warning};
pub use error::{CasterError, Category, ErrorCode, Recovery, Remediation};
pub use schema::schemas;

/// The static leak terms (architecture §12.4), matched case-insensitively. Shared by `formats::leak` and
/// `xtask guard-scan`, which adds `projects/` and `credentials` for the guard binary (architecture §2).
pub const LEAK_TERMS: &[&str] = &[
    "claude",
    "anthropic",
    "opus",
    "sonnet",
    "haiku",
    "orchestrat",
    "caster-ops",
    ".claude",
];
