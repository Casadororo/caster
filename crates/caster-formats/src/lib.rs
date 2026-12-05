//! caster-formats: parsers, renderers and lints for the project's files (architecture §6.6, §7.5): briefs,
//! reviews, lane reports, questions, decisions, STATUS, queue notes, the plan, a specialist's exam and rubric, and
//! the secret lint.
//!
//! The signatures are frozen by the bootstrap; slice F3 implements the bodies (build plan §1.2). Every writer
//! here passes the user-supplied text through the secret lint ([`secrets`]): the fallible writers
//! (`questions::answer`, `plan::add`, `review::decide`) refuse a secret with [`FormatError::Secret`]; the writers
//! whose frozen signature cannot fail (`questions::add`, `decisions::append`, `queue::note`, `status::line`,
//! `review::render_md`) redact each secret value, and each has a `_checked` twin that refuses instead, which the
//! ops call so the refusal reaches the caller as `SECRET_DETECTED`.

pub mod brief;
pub mod decisions;
pub mod exam;
pub mod plan;
pub mod questions;
pub mod queue;
pub mod report;
pub mod review;
pub mod rubric;
pub mod secrets;
pub mod status;
pub mod stream;

use caster_contracts::{CasterError, ErrorCode};

/// A character that hides text, or reorders what a reader sees against what a model reads, in words quoted into a
/// prompt or shown for a confirmation: a control character (Unicode Cc), the soft hyphen (U+00AD), the Arabic letter
/// mark (U+061C), the Mongolian vowel separator (U+180E), the zero-width and direction marks (U+200B-U+200F), the
/// line and paragraph separators and the bidi embeddings and overrides (U+2028-U+202E), the word joiner, invisible
/// operators and bidi isolates (U+2060-U+2069), the byte order mark (U+FEFF), the interlinear annotation marks
/// (U+FFF9-U+FFFB) and the tag characters (U+E0000-U+E007F), which spell invisible ASCII.
pub fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{2069}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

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
