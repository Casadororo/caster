//! Lane reports (architecture §6.6), parsed with lenient keys.

use crate::FormatError;
use caster_contracts::report::LaneReport;

/// Parses a lane report of at most `max_lines` lines.
pub fn parse_lane_report(_text: &str, _max_lines: usize) -> Result<LaneReport, FormatError> {
    todo!("F3")
}
