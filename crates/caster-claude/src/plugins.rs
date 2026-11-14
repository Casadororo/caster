//! The `claude plugin …` calls of [`crate::ClaudePlugins`] (architecture §10.1): their argv and the parsers of
//! their JSON output. Confirmed with `claude plugin <cmd> --help` (fact V7's method, `cli-readonly`):
//!
//! - `claude plugin list --json`: a JSON array of `{id: "<name>@<marketplace>", version, scope, enabled,
//!   installPath, …}`; `scope` is `user`, `project`, `local`, or `managed` / `synced` for installs the user did
//!   not make in a settings scope;
//! - `claude plugin marketplace add <source> --scope user|project|local`, `… marketplace remove <name>` (every
//!   scope);
//! - `claude plugin install|uninstall <plugin> --scope user|project|local`, run in the project for the project
//!   and local scopes; `claude plugin update <plugin>`;
//! - `claude plugin validate --json <path>`: `{success, manifest: {file, errors, warnings}, contents: [{file,
//!   errors, warnings}], …}`, each finding `{path, message}`; exit 1 when invalid.
//!
//! No call passes `-y`: an install that needs a marketplace-declared command confirmed fails instead of
//! accepting a command nobody saw.

use caster_contracts::adopt::{PluginInfo, Scope};
use caster_contracts::{CasterError, ErrorCode};
use serde_json::Value;

/// The `--scope` word of a scope.
pub fn scope_word(scope: Scope) -> Result<&'static str, CasterError> {
    match scope {
        Scope::User => Ok("user"),
        Scope::Project => Ok("project"),
        Scope::Local => Ok("local"),
        _ => Err(CasterError::new(ErrorCode::Usage, "unsupported plugin scope")),
    }
}

/// The scope of a `scope` word. Installs outside the settings scopes (`managed` by policy, `synced` from the
/// account) are machine-wide, so they read as `user`.
pub fn scope_of(word: &str) -> Scope {
    match word {
        "project" => Scope::Project,
        "local" => Scope::Local,
        _ => Scope::User,
    }
}

/// The plugins of `claude plugin list --json`; `None` when the text is not a JSON array.
pub fn parse_list(text: &str) -> Option<Vec<PluginInfo>> {
    let arr: Vec<Value> = serde_json::from_value(crate::util::cli_json(text, '[')?).ok()?;
    Some(
        arr.iter()
            .filter(|v| v.is_object())
            .map(|v| {
                let id = v["id"].as_str().or(v["name"].as_str()).unwrap_or("");
                let (name, marketplace) = id.split_once('@').unwrap_or((id, ""));
                let mut p = PluginInfo::default();
                p.name = name.to_string();
                p.marketplace = v["marketplace"].as_str().unwrap_or(marketplace).to_string();
                p.version = v["version"].as_str().unwrap_or("").to_string();
                p.scope = scope_of(v["scope"].as_str().unwrap_or("user"));
                p.enabled = v["enabled"].as_bool().unwrap_or(true);
                p.path = v["installPath"].as_str().filter(|s| !s.is_empty()).map(String::from);
                p.project = v["projectPath"].as_str().filter(|s| !s.is_empty()).map(String::from);
                p
            })
            .collect(),
    )
}

/// The findings of a `claude plugin validate --json` report: every error and warning of the manifest and of
/// the contents, as `error: <file>: <path>: <message>`. Empty means valid under `--strict`. `None` when the text
/// is not a report.
pub fn parse_validate(text: &str) -> Option<Vec<String>> {
    let v = crate::util::cli_json(text, '{')?;
    if !v.is_object() || !(v.get("manifest").is_some() || v.get("success").is_some()) {
        return None;
    }
    let mut out = Vec::new();
    let mut add = |part: &Value| {
        let file = part["file"].as_str().unwrap_or("");
        for (key, word) in [("errors", "error"), ("warnings", "warning")] {
            for f in part[key].as_array().into_iter().flatten() {
                let path = f["path"].as_str().unwrap_or("");
                let msg = f["message"].as_str().unwrap_or("").trim();
                let mut line = format!("{word}: {file}");
                if !path.is_empty() {
                    line.push_str(&format!(": {path}"));
                }
                line.push_str(&format!(": {msg}"));
                out.push(line);
            }
        }
    };
    add(&v["manifest"]);
    for c in v["contents"].as_array().into_iter().flatten() {
        add(c);
    }
    if out.is_empty() && v["success"] == Value::Bool(false) {
        out.push("error: the plugin did not validate".to_string());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_plugin_list_json_maps_to_plugin_info() {
        let text = r#"[{"id":"caster@caster-local","version":"0.1.0+1a2b3c4d","scope":"local","enabled":true,
            "installPath":"/data/plugins/cache/caster","projectPath":"/work/app","installedAt":"2026-11-01T00:00:00Z","errors":[]},
            {"id":"other@market","version":"2.0.0","scope":"managed","enabled":false,"installPath":""},
            "not an object"]"#;
        let list = parse_list(text).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "caster");
        assert_eq!(list[0].marketplace, "caster-local");
        assert_eq!(list[0].version, "0.1.0+1a2b3c4d");
        assert_eq!(list[0].scope, Scope::Local);
        assert!(list[0].enabled);
        assert_eq!(list[0].path.as_deref(), Some("/data/plugins/cache/caster"));
        assert_eq!(list[0].project.as_deref(), Some("/work/app"));
        assert_eq!(list[1].scope, Scope::User, "a managed install is machine-wide");
        assert!(!list[1].enabled);
        assert_eq!(list[1].path, None);
        assert_eq!(list[1].project, None);
        assert!(parse_list("{}").is_none());
        assert_eq!(parse_list("[]").unwrap(), Vec::new());
    }

    #[test]
    fn claude_plugin_validate_report_lists_errors_and_warnings() {
        let text = r#"{"success":false,"strict":false,"target":"/p/.claude-plugin/plugin.json",
            "manifest":{"file":"/p/.claude-plugin/plugin.json","type":"plugin",
              "errors":[{"path":"name","message":"Invalid input: expected string","code":null}],
              "warnings":[],"notes":[]},
            "contents":[{"file":"/p/skills/s1/SKILL.md","type":"skill","errors":[],
              "warnings":[{"path":"description","message":"No description in frontmatter.","code":null}]}],
            "directory":{"findings":[{"code":"README_MISSING","severity":"error"}]}}"#;
        let found = parse_validate(text).unwrap();
        assert_eq!(
            found,
            [
                "error: /p/.claude-plugin/plugin.json: name: Invalid input: expected string",
                "warning: /p/skills/s1/SKILL.md: description: No description in frontmatter.",
            ],
            "the directory profile's findings are not plugin validity"
        );
        let ok = r#"{"success":true,"manifest":{"file":"/p","errors":[],"warnings":[]},"contents":[]}"#;
        assert_eq!(parse_validate(ok).unwrap(), Vec::<String>::new());
        let bare = r#"{"success":false,"manifest":{},"contents":[]}"#;
        assert_eq!(parse_validate(bare).unwrap().len(), 1);
        assert!(parse_validate("Validating…").is_none());
        assert!(parse_validate("[]").is_none());
    }

    #[test]
    fn claude_plugin_scope_words_round_trip() {
        for s in [Scope::User, Scope::Project, Scope::Local] {
            assert_eq!(scope_of(scope_word(s).unwrap()), s);
        }
    }
}
