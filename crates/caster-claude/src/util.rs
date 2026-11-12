//! Small readers and formatters shared by this crate's parsers (the cockpit's `sources` helpers).

use chrono::{DateTime, Utc};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// An RFC 3339 timestamp, in UTC.
pub(crate) fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

/// Milliseconds since the epoch.
pub(crate) fn millis(ms: i64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(ms)
}

/// A file's modification time.
pub(crate) fn mtime(p: &Path) -> Option<DateTime<Utc>> {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .map(DateTime::<Utc>::from)
}

/// The last `bytes` of a file, starting at a line boundary.
pub(crate) fn tail(p: &Path, bytes: u64) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?;
    let len = f.metadata()?.len();
    let start = len.saturating_sub(bytes);
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    Ok(if start > 0 {
        text.split_once('\n').map(|(_, r)| r.to_string()).unwrap_or_default()
    } else {
        text
    })
}

/// The first line of a file (reads at most 64 KiB).
pub(crate) fn first_line(p: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut buf = vec![0u8; 64 * 1024];
    let n = f.read(&mut buf)?;
    let text = String::from_utf8_lossy(&buf[..n]);
    Ok(text.lines().next().unwrap_or("").to_string())
}

/// The bytes of a file from `from` to its end.
pub(crate) fn read_from(p: &Path, from: u64) -> std::io::Result<Vec<u8>> {
    let mut f = std::fs::File::open(p)?;
    f.seek(SeekFrom::Start(from))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(buf)
}

/// Shortens to `n` chars on one line.
pub(crate) fn one_line(s: &str, n: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= n {
        flat
    } else {
        let mut cut: String = flat.chars().take(n.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}

/// A duration in seconds as a short word: `45s`, `5m`, `2h05`, `1d03h`.
pub(crate) fn span(s: i64) -> String {
    let s = s.max(0);
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m", s / 60)
    } else if s < 86_400 {
        format!("{}h{:02}", s / 3600, (s % 3600) / 60)
    } else {
        format!("{}d{:02}h", s / 86_400, (s % 86_400) / 3600)
    }
}

/// Every JSON line of a transcript; lines that do not parse are skipped.
pub(crate) fn json_lines(p: &Path) -> std::io::Result<Vec<serde_json::Value>> {
    let bytes = std::fs::read(p)?;
    Ok(bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
        .filter_map(|l| serde_json::from_slice(l).ok())
        .collect())
}

/// The context size of an assistant message's usage: input, cache read and cache write tokens.
pub(crate) fn context_tokens(usage: &serde_json::Value) -> u64 {
    ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]
        .iter()
        .map(|k| usage[*k].as_u64().unwrap_or(0))
        .sum()
}

/// A display path with `/` separators.
pub(crate) fn display_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The JSON document a CLI printed: the whole output, else what follows the first line that opens with `open`
/// (`[` or `{`), so a notice printed before the document does not hide it.
pub(crate) fn cli_json(text: &str, open: char) -> Option<serde_json::Value> {
    let text = text.trim();
    if let Ok(v) = serde_json::from_str(text) {
        return Some(v);
    }
    let at = text
        .match_indices('\n')
        .map(|(i, _)| i + 1)
        .find(|i| text[*i..].starts_with(open))?;
    serde_json::from_str(&text[at..]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_util_span_reads_as_words() {
        assert_eq!(span(-3), "0s");
        assert_eq!(span(45), "45s");
        assert_eq!(span(317), "5m");
        assert_eq!(span(7500), "2h05");
        assert_eq!(span(97_200), "1d03h");
    }

    #[test]
    fn claude_util_tail_and_lines() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("t.jsonl");
        std::fs::write(&f, "{\"a\":1}\nnot json\n\n{\"a\":2}\n").unwrap();
        assert_eq!(tail(&f, 9).unwrap(), "{\"a\":2}\n");
        assert_eq!(
            tail(&f, 8).unwrap(),
            "",
            "a read that starts mid-file drops its first line"
        );
        assert_eq!(
            tail(&f, 1000).unwrap().lines().count(),
            4,
            "a read from the start keeps every line"
        );
        assert_eq!(first_line(&f).unwrap(), "{\"a\":1}");
        assert_eq!(json_lines(&f).unwrap().len(), 2);
        assert_eq!(read_from(&f, 17).unwrap(), b"\n{\"a\":2}\n");
        assert_eq!(one_line("a\n b", 10), "a b");
        assert_eq!(one_line("abcdef", 4), "abc…");
    }

    #[test]
    fn claude_util_cli_json_skips_a_notice() {
        assert_eq!(cli_json(" [1] \n", '['), Some(serde_json::json!([1])));
        assert_eq!(
            cli_json("Update available\n[1,2]\n", '['),
            Some(serde_json::json!([1, 2]))
        );
        assert_eq!(cli_json("note\n{\"a\":1}", '{'), Some(serde_json::json!({"a": 1})));
        assert_eq!(cli_json("note [1]", '['), None);
        assert_eq!(cli_json("", '['), None);
    }
}
