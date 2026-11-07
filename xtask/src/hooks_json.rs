//! `xtask hooks-json`: checks `plugin/hooks/hooks.json` against architecture §10.4.
//!
//! | Rule | What it checks |
//! |---|---|
//! | HJ001 | the file parses and wraps the event map in a top-level `"hooks"` object |
//! | HJ002 | every event is one caster handles, and each holds `{matcher?, hooks: [...]}` groups |
//! | HJ003 | no `async`, `asyncRewake` or `if` field anywhere (R-SEND-01; corrections never rewrite input) |
//! | HJ004 | every matcher is a plain alternation of tool or source names (a trailing `.*` allowed) |
//! | HJ005 | every entry is exec form: `type` `command`, `command` the caster binary, `args` `["hook", <handler>]` |
//! | HJ006 | the handler exists and serves the event it is listed under |
//! | HJ007 | every entry has a `timeout` of 1 to 60 seconds |
//! | HJ008 | `onFailure` is set on every entry or on none; PreToolUse entries share the blocking value, which no other event uses |

use crate::util::{Finding, fail, report, root_or_default};
use anyhow::{Context, Result};
use caster_contracts::hook::HookEvent;
use regex::Regex;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The hooks file, relative to the root.
pub const HOOKS_JSON: &str = "plugin/hooks/hooks.json";

/// Fields no hooks.json entry may carry, at any depth.
const FORBIDDEN: &[&str] = &["async", "asyncRewake", "if"];

#[derive(Debug, Clone, Default, clap::Args)]
pub struct HooksJsonArgs {
    /// The file to check; defaults to plugin/hooks/hooks.json under the root.
    #[arg(long, value_name = "FILE")]
    pub file: Option<PathBuf>,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// Every finding for a hooks.json text, reported against `path`.
pub fn check_text(path: &str, text: &str) -> Vec<Finding> {
    let mut f = Vec::new();
    let doc: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return vec![Finding::file(path, "HJ001", format!("not valid JSON: {e}"))],
    };
    let Some(top) = doc.as_object() else {
        return vec![Finding::file(path, "HJ001", "the top level must be an object")];
    };
    for key in top.keys() {
        if key != "hooks" && key != "description" {
            f.push(Finding::file(
                path,
                "HJ001",
                format!("unexpected top-level key {key:?}: events go under \"hooks\""),
            ));
        }
    }
    forbidden_fields(path, &doc, "", &mut f);
    let Some(events) = top.get("hooks").and_then(Value::as_object) else {
        f.push(Finding::file(
            path,
            "HJ001",
            "no top-level \"hooks\" object wrapping the event map",
        ));
        return f;
    };
    let matcher_re = Regex::new(r"^[A-Za-z][A-Za-z0-9_]*(\.\*)?$").expect("matcher regex");
    // (event, onFailure) of every entry, for HJ008.
    let mut failures: Vec<(String, Option<String>)> = Vec::new();
    for (event, groups) in events {
        let Some(served) = HookEvent::ALL.iter().find(|e| e.event_name() == event) else {
            f.push(Finding::file(
                path,
                "HJ002",
                format!("{event} is not an event caster handles"),
            ));
            continue;
        };
        let Some(groups) = groups.as_array() else {
            f.push(Finding::file(
                path,
                "HJ002",
                format!("{event} must be an array of matcher groups"),
            ));
            continue;
        };
        for (gi, group) in groups.iter().enumerate() {
            let at = format!("{event}[{gi}]");
            let Some(g) = group.as_object() else {
                f.push(Finding::file(path, "HJ002", format!("{at} must be an object")));
                continue;
            };
            for key in g.keys() {
                if key != "matcher" && key != "hooks" && !FORBIDDEN.contains(&key.as_str()) {
                    f.push(Finding::file(
                        path,
                        "HJ002",
                        format!("{at} has an unexpected key {key:?}"),
                    ));
                }
            }
            match g.get("matcher") {
                None => {}
                Some(Value::String(m)) if m.is_empty() || m == "*" => {}
                Some(Value::String(m)) => {
                    if !m.split('|').all(|alt| matcher_re.is_match(alt)) {
                        f.push(Finding::file(
                            path,
                            "HJ004",
                            format!("{at}: matcher {m:?} is not a plain alternation such as \"Bash|PowerShell\""),
                        ));
                    }
                }
                Some(_) => f.push(Finding::file(
                    path,
                    "HJ004",
                    format!("{at}: the matcher must be a string"),
                )),
            }
            let Some(entries) = g.get("hooks").and_then(Value::as_array) else {
                f.push(Finding::file(path, "HJ002", format!("{at} has no \"hooks\" array")));
                continue;
            };
            for (ei, entry) in entries.iter().enumerate() {
                let at = format!("{at}.hooks[{ei}]");
                check_entry(path, &at, *served, entry, &mut f);
                failures.push((
                    event.clone(),
                    entry.get("onFailure").and_then(Value::as_str).map(str::to_string),
                ));
            }
        }
    }
    on_failure_findings(path, &failures, &mut f);
    f
}

fn forbidden_fields(path: &str, v: &Value, at: &str, f: &mut Vec<Finding>) {
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                let here = if at.is_empty() { k.clone() } else { format!("{at}.{k}") };
                if FORBIDDEN.contains(&k.as_str()) {
                    f.push(Finding::file(
                        path,
                        "HJ003",
                        format!("{here}: the {k:?} field is not allowed"),
                    ));
                }
                forbidden_fields(path, child, &here, f);
            }
        }
        Value::Array(items) => {
            for (i, child) in items.iter().enumerate() {
                forbidden_fields(path, child, &format!("{at}[{i}]"), f);
            }
        }
        _ => {}
    }
}

fn check_entry(path: &str, at: &str, served: HookEvent, entry: &Value, f: &mut Vec<Finding>) {
    if entry.get("type").and_then(Value::as_str) != Some("command") {
        f.push(Finding::file(
            path,
            "HJ005",
            format!("{at}: \"type\" must be \"command\""),
        ));
    }
    match entry.get("command").and_then(Value::as_str) {
        Some(cmd) if is_caster_binary(cmd) => {}
        Some(cmd) => f.push(Finding::file(
            path,
            "HJ005",
            format!("{at}: command {cmd:?} must be the caster binary alone (exec form, arguments in \"args\")"),
        )),
        None => f.push(Finding::file(path, "HJ005", format!("{at}: no \"command\""))),
    }
    let args: Vec<&str> = entry
        .get("args")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    match args.as_slice() {
        ["hook", handler] => match HookEvent::from_handler(handler) {
            Some(h) if h == served => {}
            Some(h) => f.push(Finding::file(
                path,
                "HJ006",
                format!(
                    "{at}: handler {handler} serves {}, not {}",
                    h.event_name(),
                    served.event_name()
                ),
            )),
            None => f.push(Finding::file(
                path,
                "HJ006",
                format!("{at}: no handler named {handler:?}"),
            )),
        },
        _ => f.push(Finding::file(
            path,
            "HJ005",
            format!("{at}: \"args\" must be [\"hook\", \"<handler>\"]"),
        )),
    }
    match entry.get("timeout").and_then(Value::as_u64) {
        Some(t) if (1..=60).contains(&t) => {}
        _ => f.push(Finding::file(
            path,
            "HJ007",
            format!("{at}: \"timeout\" must be 1 to 60 seconds"),
        )),
    }
}

/// `caster`, or a path whose file name is `caster` or `caster.exe` (a materialised copy, architecture §9).
fn is_caster_binary(cmd: &str) -> bool {
    if cmd == "caster" {
        return true;
    }
    let name = cmd.rsplit(['/', '\\']).next().unwrap_or(cmd);
    (name == "caster" || name.eq_ignore_ascii_case("caster.exe"))
        && (cmd.starts_with('/') || cmd.contains(":\\") || cmd.contains(":/"))
}

fn on_failure_findings(path: &str, entries: &[(String, Option<String>)], f: &mut Vec<Finding>) {
    let set = entries.iter().filter(|(_, v)| v.is_some()).count();
    if set == 0 {
        return;
    }
    if set != entries.len() {
        f.push(Finding::file(
            path,
            "HJ008",
            "\"onFailure\" must be set on every entry or on none",
        ));
        return;
    }
    let pre = HookEvent::PreToolUse.event_name();
    let mut blocking: Vec<&str> = entries
        .iter()
        .filter(|(e, _)| e == pre)
        .filter_map(|(_, v)| v.as_deref())
        .collect();
    let mut other: Vec<&str> = entries
        .iter()
        .filter(|(e, _)| e != pre)
        .filter_map(|(_, v)| v.as_deref())
        .collect();
    blocking.sort_unstable();
    blocking.dedup();
    other.sort_unstable();
    other.dedup();
    if blocking.len() > 1 {
        f.push(Finding::file(
            path,
            "HJ008",
            format!("PreToolUse entries use different onFailure values: {blocking:?}"),
        ));
    }
    if other.len() > 1 {
        f.push(Finding::file(
            path,
            "HJ008",
            format!("non-PreToolUse entries use different onFailure values: {other:?}"),
        ));
    }
    if let Some(b) = blocking.iter().find(|b| other.contains(b)) {
        f.push(Finding::file(
            path,
            "HJ008",
            format!("{b:?} is the blocking value of PreToolUse; other events must not block on failure"),
        ));
    }
}

pub fn check(root: &Path, file: Option<&Path>) -> Result<Vec<Finding>> {
    let path = file.map_or_else(|| root.join(HOOKS_JSON), Path::to_path_buf);
    let shown = crate::util::rel(root, &path);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(vec![Finding::file(shown, "HJ001", "missing")]);
        }
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    Ok(check_text(&shown, &text))
}

pub fn run(args: &HooksJsonArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    match check(&root, args.file.as_deref()) {
        Ok(f) => report("hooks-json", f, "architecture §10.4"),
        Err(e) => fail("hooks-json", &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(handler: &str, timeout: u64, on_failure: &str) -> String {
        format!(
            r#"{{"type":"command","command":"caster","args":["hook","{handler}"],"timeout":{timeout},"onFailure":"{on_failure}"}}"#
        )
    }

    fn good() -> String {
        format!(
            r#"{{"hooks":{{
              "SessionStart":[{{"matcher":"startup|resume|compact|clear","hooks":[{}]}}],
              "UserPromptSubmit":[{{"hooks":[{}]}}],
              "PreToolUse":[{{"matcher":"Bash|PowerShell","hooks":[{}]}},
                            {{"matcher":"mcp__plugin_caster_team__.*","hooks":[{}]}}],
              "PostToolUse":[{{"matcher":"Bash","hooks":[{}]}}],
              "SubagentStop":[{{"hooks":[{}]}}]
            }}}}"#,
            entry("session-start", 10, "warn"),
            entry("user-prompt", 5, "warn"),
            entry("pre-tool-use", 10, "block"),
            entry("pre-tool-use", 10, "block"),
            entry("post-commit", 5, "warn"),
            entry("subagent-stop", 15, "warn"),
        )
    }

    fn rules_of(text: &str) -> Vec<String> {
        check_text("hooks.json", text).into_iter().map(|f| f.rule).collect()
    }

    #[test]
    fn hooks_json_check_accepts_a_valid_file() {
        let f = check_text("hooks.json", &good());
        assert!(f.is_empty(), "{f:#?}");
    }

    #[test]
    fn hooks_json_check_requires_the_wrapper_and_known_events() {
        assert_eq!(rules_of(r#"{"PreToolUse":[]}"#), ["HJ001", "HJ001"]);
        assert_eq!(rules_of("not json"), ["HJ001"]);
        let unknown = good().replacen("\"SubagentStop\"", "\"Notification\"", 1);
        assert_eq!(rules_of(&unknown), ["HJ002"]);
    }

    #[test]
    fn hooks_json_check_refuses_async_and_if_fields() {
        let with_async = good().replacen(r#""timeout":5,"#, r#""timeout":5,"async":true,"#, 1);
        assert_eq!(rules_of(&with_async), ["HJ003"]);
        let with_rewake = good().replacen(r#""timeout":5,"#, r#""timeout":5,"asyncRewake":true,"#, 1);
        assert_eq!(rules_of(&with_rewake), ["HJ003"]);
        let with_if = good().replacen(
            r#""matcher":"Bash","#,
            r#""matcher":"Bash","if":"Bash(git commit *)","#,
            1,
        );
        assert_eq!(rules_of(&with_if), ["HJ003"]);
    }

    #[test]
    fn hooks_json_check_matchers_handlers_and_timeouts() {
        let regex_matcher = good().replacen(r#""Bash|PowerShell""#, r#""Bash(git.*)|Edit""#, 1);
        assert_eq!(rules_of(&regex_matcher), ["HJ004"]);
        let wrong_handler = good().replacen("post-commit", "pre-compact", 1);
        assert_eq!(rules_of(&wrong_handler), ["HJ006"]);
        let no_handler = good().replacen("post-commit", "post-everything", 1);
        assert_eq!(rules_of(&no_handler), ["HJ006"]);
        let shell_form = good().replacen(r#""command":"caster","#, r#""command":"caster hook x","#, 1);
        assert_eq!(rules_of(&shell_form), ["HJ005"]);
        let no_timeout = good().replacen(r#""timeout":15,"#, "", 1);
        assert_eq!(rules_of(&no_timeout), ["HJ007"]);
        let absolute = good().replace(r#""command":"caster""#, r#""command":"C:\\tools\\caster.exe""#);
        assert!(rules_of(&absolute).is_empty());
    }

    #[test]
    fn hooks_json_check_on_failure_values() {
        let mixed = good().replacen(r#","onFailure":"warn""#, "", 1);
        assert_eq!(rules_of(&mixed), ["HJ008"]);
        let none = good()
            .replace(r#","onFailure":"warn""#, "")
            .replace(r#","onFailure":"block""#, "");
        assert!(rules_of(&none).is_empty());
        let non_blocking_pre = good().replacen(r#""onFailure":"block""#, r#""onFailure":"warn""#, 1);
        let r = rules_of(&non_blocking_pre);
        assert!(r.iter().all(|x| x == "HJ008") && r.len() == 2, "{r:?}");
    }
}
