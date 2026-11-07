//! Small text helpers shared by the readers (ported from the cockpit's `sources/mod.rs`).

use chrono::{DateTime, Utc};

/// An RFC 3339 time in UTC; `None` when it does not parse.
pub fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

/// Flattens whitespace onto one line and shortens to `n` characters, ending a cut with `…`.
pub fn one_line(s: &str, n: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= n {
        flat
    } else {
        let mut cut: String = flat.chars().take(n.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_flattens_and_cuts() {
        assert_eq!(one_line("a\n  b\tc", 10), "a b c");
        assert_eq!(one_line("abcdefghij", 5), "abcd…");
    }

    #[test]
    fn io_parse_time_reads_offsets_as_utc() {
        let t = parse_time(" 2026-10-31T17:20:00-03:00\n").unwrap();
        assert_eq!(t.to_rfc3339(), "2026-10-31T20:20:00+00:00");
        assert!(parse_time("yesterday").is_none());
    }
}
