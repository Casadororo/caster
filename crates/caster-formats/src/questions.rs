//! The owner's `questions.md` (architecture §6.6), generalised by [`Locale`]: parse, add, answer, and the HTML
//! board.

use crate::FormatError;
use caster_contracts::locale::Locale;
use caster_contracts::owner::{NewQuestion, Question};

/// One numbered option of a question's body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuestionItem {
    /// The option's number as written ("0", "1" ...).
    pub k: String,
    /// The option without its answer, default or recommendation marks.
    pub text: String,
    /// Its first clause, for one-line lists.
    pub short: String,
    /// The default the option carries; an "A (default), or B?" option has the locale's default word and
    /// `is_default`.
    pub default: Option<String>,
    pub is_default: bool,
    /// Marked as the recommendation.
    pub rec: bool,
    /// What follows its answer marker (empty when open).
    pub answer: Option<String>,
}

/// A question's body, read for the card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParsedQuestion {
    /// Paragraphs before the options (lines reflowed).
    pub context: Vec<String>,
    pub items: Vec<QuestionItem>,
    /// Paragraphs after the options.
    pub tail: Vec<String>,
}

pub fn parse(_text: &str, _loc: &Locale) -> Vec<Question> {
    todo!("F3")
}

pub fn parse_item(_body: &str, _loc: &Locale) -> ParsedQuestion {
    todo!("F3")
}

/// The file with the question appended, and its number.
pub fn add(_text: &str, _q: &NewQuestion, _loc: &Locale) -> (String, u32) {
    todo!("F3")
}

/// The file with question `n` answered.
pub fn answer(_text: &str, _n: u32, _a: &str, _loc: &Locale) -> Result<String, FormatError> {
    todo!("F3")
}

pub fn board_html(_qs: &[Question], _loc: &Locale) -> String {
    todo!("F3")
}
