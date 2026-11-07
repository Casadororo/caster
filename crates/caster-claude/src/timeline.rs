//! The longest waits of a transcript, by configurable categories.

use caster_contracts::measure::Timeline;
use std::path::Path;

/// The `n` longest waits; `categories` maps a pattern to a category name.
pub fn longest_waits(_path: &Path, _n: usize, _categories: &[(String, String)]) -> Timeline {
    todo!("F5")
}
