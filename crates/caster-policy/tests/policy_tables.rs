//! The policy tables of `fixtures/policy` (architecture §11, §17): one test function per rule file, each with
//! at least 3 deny and 3 allow cases. Every case states the verdict and, for a deny or an ask, the rule. A case's
//! `files` (absolute path to text) are the script files the check may read, and its `unreadable` (absolute path to
//! the decoded start of the file, empty when unknown) the files a reader found but could not read in full
//! (`caster_policy::ScriptFile::Unreadable`), and its `binary` (absolute paths) the native executables
//! (`ScriptFile::Binary`); no case touches the disk. A case runs with both reader forms, `read_script_file` and the
//! text-only `read_script`, and must hold for each, unless it names one in `reader` (`file` or `text`) or has
//! `unreadable` or `binary` rows, which only `read_script_file` can report.
#![cfg(feature = "primary")]

mod common;

use caster_policy::{Access, BashContext, PolicySpec, ScriptFile, Shell, Verdict, check_bash_with, check_path};
use common::{fixture, merge, root, runs_here};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    command: Option<String>,
    path: Option<String>,
    access: Option<String>,
    shell: Option<String>,
    actor: Option<String>,
    #[serde(default)]
    background: bool,
    cwd: Option<String>,
    branch: Option<String>,
    os: Option<String>,
    expect: String,
    rule: Option<String>,
    #[allow(dead_code)]
    note: Option<String>,
    spec: Option<toml::Table>,
    files: Option<toml::Table>,
    unreadable: Option<toml::Table>,
    binary: Option<Vec<String>>,
    reader: Option<String>,
}

/// A path as the tables compare it: `/` separators, and case-insensitive on Windows.
fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

fn run_table(file: &str) {
    let base = fixture("_spec.toml");
    let table = fixture(file);
    let rule = table["rule"].as_str().expect("rule").to_string();
    let mut spec_table = base.clone();
    if let Some(toml::Value::Table(over)) = table.get("spec") {
        merge(&mut spec_table, over);
    }
    let cases: Vec<Case> = table["case"]
        .clone()
        .try_into()
        .unwrap_or_else(|e| panic!("{file}: {e}"));
    let (mut denies, mut allows) = (0, 0);
    let mut failures = Vec::new();
    for (n, case) in cases.iter().enumerate() {
        match case.expect.as_str() {
            "deny" => denies += 1,
            "allow" => allows += 1,
            "ask" => {}
            other => panic!("{file} case {n}: unknown expect {other}"),
        }
        if !runs_here(case.os.as_deref()) {
            continue;
        }
        let mut t = spec_table.clone();
        if let Some(over) = &case.spec {
            merge(&mut t, over);
        }
        if let Some(actor) = &case.actor {
            t.insert("actor".into(), toml::Value::String(actor.clone()));
        }
        let spec: PolicySpec = toml::Value::Table(t)
            .try_into()
            .unwrap_or_else(|e| panic!("{file} case {n}: {e}"));
        let what = case.command.clone().or_else(|| case.path.clone()).unwrap_or_default();
        let verdicts: Vec<Verdict> = match (&case.command, &case.path) {
            (Some(command), None) => {
                let shell = match case.shell.as_deref() {
                    Some("powershell") => Shell::PowerShell,
                    None | Some("sh") => Shell::Sh,
                    Some(other) => panic!("{file} case {n}: unknown shell {other}"),
                };
                let cwd = case.cwd.as_ref().map(PathBuf::from);
                let files: Vec<(String, String)> = case
                    .files
                    .iter()
                    .flatten()
                    .map(|(k, v)| (path_key(Path::new(k)), v.as_str().expect("file text").to_string()))
                    .collect();
                let unread: Vec<(String, String)> = case
                    .unreadable
                    .iter()
                    .flatten()
                    .map(|(k, v)| (path_key(Path::new(k)), v.as_str().expect("file head").to_string()))
                    .collect();
                let read = |p: &Path| {
                    let k = path_key(p);
                    files.iter().find(|(f, _)| *f == k).map(|(_, t)| t.clone())
                };
                let binary: Vec<String> = case.binary.iter().flatten().map(|p| path_key(Path::new(p))).collect();
                let read_file = |p: &Path| {
                    let k = path_key(p);
                    if binary.contains(&k) {
                        return Some(ScriptFile::Binary);
                    }
                    match unread.iter().find(|(f, _)| *f == k) {
                        Some((_, head)) => Some(ScriptFile::Unreadable { head: head.clone() }),
                        None => read(p).map(ScriptFile::Text),
                    }
                };
                let file_only = !unread.is_empty() || !binary.is_empty();
                let (with_file, with_text) = match case.reader.as_deref() {
                    None => (true, !file_only),
                    Some("file") => (true, false),
                    Some("text") if !file_only => (false, true),
                    Some(other) => panic!("{file} case {n}: reader {other} cannot run this case"),
                };
                let mut ctx = BashContext::default();
                ctx.cwd = cwd.as_deref();
                ctx.branch = case.branch.as_deref();
                let mut verdicts = Vec::new();
                if with_file {
                    ctx.read_script_file = Some(&read_file);
                    verdicts.push(check_bash_with(&spec, command, shell, case.background, &ctx));
                }
                if with_text {
                    ctx.read_script_file = None;
                    ctx.read_script = Some(&read);
                    verdicts.push(check_bash_with(&spec, command, shell, case.background, &ctx));
                }
                verdicts
            }
            (None, Some(path)) => {
                let access = match case.access.as_deref() {
                    Some("write") => Access::Write,
                    None | Some("read") => Access::Read,
                    Some("search") => Access::Search,
                    Some(other) => panic!("{file} case {n}: unknown access {other}"),
                };
                let cwd = case
                    .cwd
                    .as_ref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(format!("{}/wt/lane", root())));
                vec![check_path(&spec, path, &cwd, access, &|_| None)]
            }
            _ => panic!("{file} case {n}: give exactly one of command and path"),
        };
        let want = case.rule.as_deref().unwrap_or(&rule);
        for verdict in &verdicts {
            let ok = match (case.expect.as_str(), verdict) {
                ("allow", Verdict::Allow) => true,
                ("deny", Verdict::Deny { rule, reason, .. }) => *rule == want && !reason.is_empty(),
                ("ask", Verdict::Ask { rule, reason }) => *rule == want && !reason.is_empty(),
                _ => false,
            };
            if !ok {
                failures.push(format!(
                    "  case {n} `{what}`: expected {} {want}, got {verdict:?}",
                    case.expect
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{file}:\n{}", failures.join("\n"));
    assert!(
        denies >= 3 && allows >= 3,
        "{file}: {denies} deny and {allows} allow cases; at least 3 of each"
    );
}

#[test]
fn policy_table_r_git_01() {
    run_table("r_git_01.toml");
}

#[test]
fn policy_table_r_git_02() {
    run_table("r_git_02.toml");
}

#[test]
fn policy_table_r_git_03() {
    run_table("r_git_03.toml");
}

#[test]
fn policy_table_r_git_04() {
    run_table("r_git_04.toml");
}

#[test]
fn policy_table_r_own_01() {
    run_table("r_own_01.toml");
}

#[test]
fn policy_table_r_claude_01() {
    run_table("r_claude_01.toml");
}

#[test]
fn policy_table_r_ctx_01() {
    run_table("r_ctx_01.toml");
}

#[test]
fn policy_table_r_lane_01() {
    run_table("r_lane_01.toml");
}

#[test]
fn policy_table_r_lane_02() {
    run_table("r_lane_02.toml");
}

#[test]
fn policy_table_r_lane_04() {
    run_table("r_lane_04.toml");
}

#[test]
fn policy_table_r_path_01() {
    run_table("r_path_01.toml");
}

#[test]
fn policy_table_r_path_02() {
    run_table("r_path_02.toml");
}

#[test]
fn policy_table_r_path_03() {
    run_table("r_path_03.toml");
}

#[test]
fn policy_table_r_rev_01() {
    run_table("r_rev_01.toml");
}

#[test]
fn policy_table_r_rev_02() {
    run_table("r_rev_02.toml");
}

#[test]
fn policy_table_r_exec_01() {
    run_table("r_exec_01.toml");
}

#[test]
fn policy_table_r_proj() {
    run_table("r_proj.toml");
}

#[test]
fn policy_table_dynamic() {
    run_table("dynamic.toml");
}

/// Every table in `fixtures/policy` has its test function above.
#[test]
fn policy_tables_are_all_run() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/policy");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .expect("fixtures/policy")
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .filter(|n| n.ends_with(".toml") && n != "_spec.toml" && n != "guard.toml")
        .collect();
    files.sort();
    let tested = [
        "dynamic.toml",
        "r_claude_01.toml",
        "r_ctx_01.toml",
        "r_exec_01.toml",
        "r_git_01.toml",
        "r_git_02.toml",
        "r_git_03.toml",
        "r_git_04.toml",
        "r_lane_01.toml",
        "r_lane_02.toml",
        "r_lane_04.toml",
        "r_own_01.toml",
        "r_path_01.toml",
        "r_path_02.toml",
        "r_path_03.toml",
        "r_proj.toml",
        "r_rev_01.toml",
        "r_rev_02.toml",
    ];
    assert_eq!(files, tested);
}

/// A deny names the exact command to use instead, when there is one.
#[test]
fn policy_deny_carries_the_hint() {
    let spec: PolicySpec = toml::Value::Table(fixture("_spec.toml")).try_into().unwrap();
    match check_bash_with(&spec, "git push origin main", Shell::Sh, false, &BashContext::default()) {
        Verdict::Deny { rule, hint, .. } => {
            assert_eq!(rule, "R-GIT-01");
            assert!(hint.is_some_and(|h| h.contains("caster push")));
        }
        other => panic!("{other:?}"),
    }
}
