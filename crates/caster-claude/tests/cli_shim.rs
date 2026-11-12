//! The `PluginSource`, `SessionLauncher` and `SessionSource` argv against a stand-in for the `claude` CLI
//! (`examples/claude_shim.rs`). No test runs the real CLI.

use caster_claude::{ClaudeHome, ClaudeLauncher, ClaudePlugins, ClaudeSessions};
use caster_contracts::ErrorCode;
use caster_contracts::adopt::Scope;
use caster_contracts::session::LaunchRequest;
use caster_op::{PluginSource, SessionLauncher, SessionSource, same_path};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// A copy of the shim in its own folder, answering with `replies`; returns the folder and the copy.
fn shim(replies: Value) -> (tempfile::TempDir, PathBuf) {
    let exe = std::env::current_exe().expect("the test binary's path");
    let built = exe
        .parent()
        .and_then(Path::parent)
        .expect("target/<profile>/deps")
        .join("examples")
        .join(format!("claude_shim{}", std::env::consts::EXE_SUFFIX));
    assert!(
        built.is_file(),
        "{} is missing: run `cargo test -p caster-claude`, which builds the examples",
        built.display()
    );
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join(format!("claude{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&built, &copy).unwrap();
    std::fs::write(dir.path().join("replies.json"), replies.to_string()).unwrap();
    (dir, copy)
}

/// The calls the shim recorded: (argv, cwd).
fn calls(dir: &Path) -> Vec<(Vec<String>, PathBuf)> {
    std::fs::read_to_string(dir.join("calls.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            let argv = v["argv"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a.as_str().unwrap().to_string())
                .collect();
            (argv, PathBuf::from(v["cwd"].as_str().unwrap()))
        })
        .collect()
}

fn argv(c: &(Vec<String>, PathBuf)) -> Vec<&str> {
    c.0.iter().map(String::as_str).collect()
}

#[test]
fn claude_plugin_source_argv_against_the_shim() {
    let list = json!([{"id":"caster@caster-local","version":"0.1.0+1a2b3c4d","scope":"local","enabled":true}]);
    let report = json!({"success":false,"manifest":{"file":"/p/plugin.json","errors":[{"path":"name","message":"missing"}],"warnings":[]},"contents":[]});
    let (dir, cli) = shim(json!([
        {"prefix": ["plugin", "list", "--json"], "stdout": list.to_string()},
        {"prefix": ["plugin", "validate"], "stdout": report.to_string(), "code": 1},
        {"prefix": ["plugin", "update"], "stderr": "Plugin \"ghost\" not found\n", "code": 1},
    ]));
    let project = tempfile::tempdir().unwrap();
    let p = ClaudePlugins::new(cli.to_string_lossy());

    let installed = p.installed().unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].name, "caster");
    assert_eq!(installed[0].scope, Scope::Local);
    p.marketplace_add("/data/caster/marketplace", Scope::User).unwrap();
    p.marketplace_remove("caster-local").unwrap();
    p.install("caster@caster-local", Scope::Local, project.path()).unwrap();
    p.uninstall("caster@caster-local", Scope::Project, project.path())
        .unwrap();
    let findings = p.validate(Path::new("/p")).unwrap();
    assert_eq!(findings, ["error: /p/plugin.json: name: missing"]);
    let err = p.update("ghost").unwrap_err();
    assert_eq!(err.code, ErrorCode::ProviderUnavailable);
    assert_eq!(
        err.message,
        "claude plugin update ghost failed (exit 1): Plugin \"ghost\" not found"
    );

    let got = calls(dir.path());
    let argvs: Vec<Vec<&str>> = got.iter().map(argv).collect();
    assert_eq!(
        argvs,
        [
            vec!["plugin", "list", "--json"],
            vec![
                "plugin",
                "marketplace",
                "add",
                "/data/caster/marketplace",
                "--scope",
                "user"
            ],
            vec!["plugin", "marketplace", "remove", "caster-local"],
            vec!["plugin", "install", "caster@caster-local", "--scope", "local"],
            vec!["plugin", "uninstall", "caster@caster-local", "--scope", "project"],
            vec!["plugin", "validate", "--json", "/p"],
            vec!["plugin", "update", "ghost"],
        ]
    );
    assert!(same_path(&got[3].1, project.path()), "install runs in the project");
    assert!(same_path(&got[4].1, project.path()), "uninstall runs in the project");
    assert!(
        !got.iter().any(|c| c.0.iter().any(|a| a == "-y" || a == "--yes")),
        "nothing is confirmed blindly"
    );
}

#[test]
fn claude_session_launcher_argv_against_the_shim() {
    let (dir, cli) = shim(json!([
        {"prefix": ["--bg"], "stdout": "Started a background session: 1b83faf0\n"},
    ]));
    let cwd = tempfile::tempdir().unwrap();
    let mut req = LaunchRequest::default();
    req.cwd = cwd.path().to_string_lossy().into_owned();
    req.prompt = "/caster:orchestrate n0nce".into();
    req.name = Some("acme".into());
    req.env.insert("CASTER_ROLE".into(), "orchestrator".into());
    req.env.insert("CASTER_UP_TOKEN".into(), "n0nce".into());
    let launched = ClaudeLauncher::new(cli.to_string_lossy()).up(&req).unwrap();
    assert_eq!(launched.short_id, "1b83faf0");
    assert_eq!(launched.name.as_deref(), Some("acme"));
    let got = calls(dir.path());
    assert_eq!(got.len(), 1);
    assert_eq!(argv(&got[0]), ["--bg", "--name", "acme", "/caster:orchestrate n0nce"]);
    assert!(
        same_path(&got[0].1, cwd.path()),
        "the session starts in the request's cwd"
    );

    let (_d2, silent) = shim(json!([]));
    let err = ClaudeLauncher::new(silent.to_string_lossy()).up(&req).unwrap_err();
    assert_eq!(err.code, ErrorCode::ProviderUnavailable);
    assert_eq!(err.message, "claude --bg printed no session ID");
}

#[test]
fn claude_session_source_argv_against_the_shim() {
    let agents = json!([
        {"id":"1b83faf0","sessionId":"1b83faf0-aaaa","name":"acme","cwd":"/w","kind":"background","state":"working","startedAt":1762000000000u64},
    ]);
    let (dir, cli) = shim(json!([{"prefix": ["agents", "--json"], "stdout": agents.to_string()}]));
    let home = tempfile::tempdir().unwrap();
    let s = ClaudeSessions::new(ClaudeHome::at(home.path()), cli.to_string_lossy());
    let active = s.sessions(false).unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].short_id, "1b83faf0");
    assert_eq!(active[0].name, "acme");
    s.sessions(true).unwrap();
    let argvs: Vec<Vec<String>> = calls(dir.path()).into_iter().map(|c| c.0).collect();
    assert_eq!(argvs, [vec!["agents", "--json"], vec!["agents", "--json", "--all"]]);
}
