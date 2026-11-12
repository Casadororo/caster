//! `claude --bg` for [`crate::ClaudeLauncher`] (`caster up`). The help text says `--bg` "prints the id that
//! `claude attach`, `logs`, `stop` and `rm` take; `claude agents` lists them", and that `-n, --name <name>` sets
//! a display name (fact V7, `cli-readonly`). The exact wording around the printed ID is not documented, so the
//! parser looks for the short ID shape that `claude agents --json` lists (eight hex digits) and otherwise takes a
//! lone word.

use caster_contracts::session::LaunchRequest;
use caster_contracts::{CasterError, ErrorCode};
use regex::Regex;
use std::sync::LazyLock;

static SHORT_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b([0-9a-f]{8})\b").expect("the short ID pattern compiles"));

/// The argv after the program: `--bg [--name <name>] <prompt>`.
pub fn argv(req: &LaunchRequest) -> Result<Vec<String>, CasterError> {
    let prompt = req.prompt.trim();
    if prompt.is_empty() {
        return Err(CasterError::new(ErrorCode::Usage, "a session launch needs a prompt"));
    }
    if prompt.starts_with('-') {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "a session prompt must not start with '-' (it would read as a flag)",
        ));
    }
    let mut out = vec!["--bg".to_string()];
    if let Some(name) = req.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        if name.starts_with('-') {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "a session name must not start with '-'",
            ));
        }
        out.push("--name".to_string());
        out.push(name.to_string());
    }
    out.push(prompt.to_string());
    Ok(out)
}

/// The short ID `claude --bg` printed.
pub fn parse_short_id(stdout: &str) -> Option<String> {
    if let Some(c) = SHORT_ID.captures(stdout) {
        return Some(c[1].to_lowercase());
    }
    let words: Vec<&str> = stdout.split_whitespace().collect();
    match words.as_slice() {
        [one] if one.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') => Some((*one).to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(prompt: &str, name: Option<&str>) -> LaunchRequest {
        let mut r = LaunchRequest::default();
        r.prompt = prompt.to_string();
        r.name = name.map(String::from);
        r
    }

    #[test]
    fn claude_launch_argv_and_short_id() {
        assert_eq!(
            argv(&req("/caster:orchestrate n0nce", Some("acme"))).unwrap(),
            ["--bg", "--name", "acme", "/caster:orchestrate n0nce"]
        );
        assert_eq!(argv(&req("go", None)).unwrap(), ["--bg", "go"]);
        assert_eq!(argv(&req("go", Some("  "))).unwrap(), ["--bg", "go"]);
        assert_eq!(argv(&req("  ", None)).unwrap_err().code, ErrorCode::Usage);
        assert_eq!(argv(&req("--resume x", None)).unwrap_err().code, ErrorCode::Usage);
        assert_eq!(argv(&req("go", Some("-x"))).unwrap_err().code, ErrorCode::Usage);

        assert_eq!(parse_short_id("Started 1B83FAF0\n").as_deref(), Some("1b83faf0"));
        assert_eq!(
            parse_short_id("session 4bac125b-7703-4c2e started in the background").as_deref(),
            Some("4bac125b")
        );
        assert_eq!(parse_short_id("job42\n").as_deref(), Some("job42"));
        assert_eq!(parse_short_id("nothing to see here"), None);
        assert_eq!(parse_short_id(""), None);
    }
}
