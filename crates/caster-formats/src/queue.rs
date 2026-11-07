//! Queue notes: `queue/<date>.md` holds lines `- 14:05 <text>`.

use crate::FormatError;
use crate::secrets;

/// One queue line, `- <time> <text>`, the text kept on one line. Secret values are redacted; [`note_checked`]
/// refuses them instead.
pub fn note(time: &str, text: &str) -> String {
    secrets::redact(&render(time, text))
}

/// [`note`], refusing with [`FormatError::Secret`] when the text carries a secret.
pub fn note_checked(time: &str, text: &str) -> Result<String, FormatError> {
    let l = render(time, text);
    secrets::check(&l)?;
    Ok(l)
}

/// The time and text of a queue line; `None` for any other line.
pub fn parse_line(line: &str) -> Option<(String, String)> {
    let rest = line.trim_end().strip_prefix("- ")?;
    let (time, text) = rest.split_once(' ').unwrap_or((rest, ""));
    let mut parts = time.split(':');
    let hh = parts.next()?;
    let mm = parts.next()?;
    let ok = |p: &str| p.len() == 2 && p.chars().all(|c| c.is_ascii_digit());
    if !ok(hh) || !ok(mm) || parts.next().is_some_and(|ss| !ok(ss)) {
        return None;
    }
    Some((time.to_string(), text.trim().to_string()))
}

fn render(time: &str, text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("- {} {text}", time.trim()).trim_end().to_string()
}
