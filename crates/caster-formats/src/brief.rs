//! Briefs: parse, lint (`BR001` … `BR009`), leak lint, acceptance lines (architecture §6.6, §8.2).

use crate::FormatError;
use caster_contracts::config::{BriefSection, ProjectExecutor};
use caster_contracts::flow::{AcceptanceCheck, Brief, LintFinding};

/// What the brief lint needs besides the brief and `[brief]`. It carries the ID check as a function, so this
/// crate does not depend on caster-core.
#[non_exhaustive]
pub struct LintCtx<'a> {
    /// Whether a string is an ID of the project's grammar.
    pub is_id: &'a dyn Fn(&str) -> bool,
    /// The ID the brief's file name gives (BR007).
    pub file_id: Option<&'a str>,
    /// Lint as this executor's brief: its word limit and forbidden terms (BR002, BR008).
    pub executor: Option<&'a ProjectExecutor>,
    /// Extra leak terms for an executor brief: the ops root, the Claude home, the user config dir and the
    /// primary repository's absolute path (§12.4).
    pub forbidden: &'a [String],
}

impl<'a> LintCtx<'a> {
    pub fn new(is_id: &'a dyn Fn(&str) -> bool) -> Self {
        Self {
            is_id,
            file_id: None,
            executor: None,
            forbidden: &[],
        }
    }
}

pub fn parse(_text: &str) -> Result<Brief, FormatError> {
    todo!("F3")
}

pub fn lint(_b: &Brief, _cfg: &BriefSection, _lc: &LintCtx) -> Vec<LintFinding> {
    todo!("F3")
}

/// [`crate::leak::scan`] applied to a brief's text (BR008).
pub fn leak_lint(_text: &str, _forbidden: &[String]) -> Vec<LintFinding> {
    todo!("F3")
}

/// The brief's acceptance checks (`run:` and `entry:` lines).
pub fn acceptance(_b: &Brief) -> &[AcceptanceCheck] {
    todo!("F3")
}
