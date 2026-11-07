//! caster-formats: parsers, renderers and lints for the project's files (architecture §6.6, §7.5): briefs,
//! reviews, lane reports, questions, decisions, STATUS, queue notes, the plan, and the secret and leak lints.
//!
//! The signatures are frozen by the bootstrap; slice F3 implements the bodies (build plan §1.2). Every writer
//! here calls [`secrets::guard`] on the user-supplied text.

pub mod brief;
pub mod decisions;
pub mod leak;
pub mod plan;
pub mod questions;
pub mod queue;
pub mod report;
pub mod review;
pub mod secrets;
pub mod status;

use caster_contracts::{CasterError, ErrorCode};

/// A format that does not parse, or a write the format refuses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FormatError {
    /// The text does not follow the format; `line` is 1-based.
    #[error("line {line}: {message}")]
    Syntax { line: u32, message: String },
    /// A required part is absent, for example a section or a field.
    #[error("missing {0}")]
    Missing(String),
    /// The item addressed does not exist, for example question 7 or finding 3.
    #[error("not found: {0}")]
    NotFound(String),
    /// The text matches a secret pattern; only the pattern class is named, never the value.
    #[error("the text matches the {class} pattern")]
    Secret { class: &'static str },
    /// The item exists but the change is refused, for example an edit of an append-only file.
    #[error("{0}")]
    Invalid(String),
}

impl FormatError {
    /// The op error: `SECRET_DETECTED` for a secret, `NOT_FOUND` for a missing item, `code` otherwise.
    pub fn into_error(self, code: ErrorCode) -> CasterError {
        let code = match &self {
            FormatError::Secret { .. } => ErrorCode::SecretDetected,
            FormatError::NotFound(_) => ErrorCode::NotFound,
            _ => code,
        };
        CasterError::new(code, self.to_string())
    }
}
