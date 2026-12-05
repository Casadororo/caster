//! The policy tables of `fixtures/policy` (architecture §11, §17): one test function per rule file, each with
//! at least 3 deny and 3 allow cases. Every case states the verdict and, for a deny or an ask, the rule. A case's
//! `files` (absolute path to text) are the script files the check may read, and its `unreadable` (absolute path to
//! the decoded start of the file, empty when unknown) the files a reader found but could not read in full
//! (`caster_policy::ScriptFile::Unreadable`), and its `binary` (absolute paths) the native executables
//! (`ScriptFile::Binary`); no case touches the disk. A case runs with both reader forms, `read_script_file` and the
//! text-only `read_script`, and must hold for each, unless it names one in `reader` (`file` or `text`) or has
//! `unreadable` or `binary` rows, which only `read_script_file` can report.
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
    run_table_over(file, &toml::Table::new());
}

/// [`run_table`] with `extra` merged over the table's spec, before each case's own.
fn run_table_over(file: &str, extra: &toml::Table) {
    let base = fixture("_spec.toml");
    let table = fixture(file);
    let rule = table["rule"].as_str().expect("rule").to_string();
    let mut spec_table = base.clone();
    if let Some(toml::Value::Table(over)) = table.get("spec") {
        merge(&mut spec_table, over);
    }
    merge(&mut spec_table, extra);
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
        .filter(|n| n.ends_with(".toml") && n != "_spec.toml")
        .collect();
    files.sort();
    let tested = [
        "dynamic.toml",
        "r_claude_01.toml",
        "r_ctx_01.toml",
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

// ---- SEC.a: where directories exist ------------------------------------------------------------------------------

/// The shell model where the directories exist (the tables have none): a `cd` it can follow keeps the cwd known,
/// one `CDPATH` may move does not; `..` is resolved where the directory before it really is, so a link and `..`
/// leave the worktree; a relative symbolic link target is read from the link's directory.
#[test]
fn shell_model_places_writes_through_existing_dirs_and_links() {
    let spec: PolicySpec = toml::Value::Table(fixture("_spec.toml")).try_into().expect("spec");
    let r = root();
    // Existing directories, and `build/l`, a link to a directory outside the worktree.
    let dirs: Vec<(String, PathBuf)> = [
        ("wt/lane", "wt/lane"),
        ("wt/lane/build", "wt/lane/build"),
        ("wt/lane/src", "wt/lane/src"),
        ("wt/lane/build/l", "outside/deep"),
        ("wt", "wt"),
        ("outside", "outside"),
        ("outside/deep", "outside/deep"),
    ]
    .iter()
    .map(|(k, v)| {
        (
            path_key(Path::new(&format!("{r}/{k}"))),
            PathBuf::from(format!("{r}/{v}")),
        )
    })
    .collect();
    let canon = move |p: &Path| dirs.iter().find(|(k, _)| *k == path_key(p)).map(|(_, v)| v.clone());
    let lane = PathBuf::from(format!("{r}/wt/lane"));
    let check = |cmd: &str| {
        let mut ctx = BashContext::default();
        ctx.cwd = Some(&lane);
        ctx.canon = Some(&canon);
        check_bash_with(&spec, &cmd.replace("{root}", r), Shell::Sh, false, &ctx)
    };
    let mut failures = Vec::new();
    for cmd in [
        "cd ./build && echo x > y",
        "cd {root}/wt/lane/src && touch y",
        "cd ./build; cd .. && touch y",
        "pushd ./build && echo x > y",
        "echo x > build/../y",
        "ln -s ../src build/src-link",
        "mkdir -p build/{a,b}",
    ] {
        let v = check(cmd);
        if !v.is_allow() {
            failures.push(format!("  `{cmd}`: expected allow, got {v:?}"));
        }
    }
    for (cmd, rule) in [
        ("cd build && echo x > y", "DYNAMIC"),
        ("(cd ./build) && echo x > y", "DYNAMIC"),
        ("cd ./missing && echo x > y", "DYNAMIC"),
        ("echo x > build/l/../y", "R-PATH-02"),
        ("rm -rf build/l/..", "R-PATH-02"),
        ("cd ./build/l/.. && touch y", "R-PATH-02"),
        ("echo x > build/l/f", "R-PATH-02"),
        ("ln -s ../../outside build/o", "R-PATH-02"),
        ("ln -s ../caster.toml build/c", "R-LANE-04"),
    ] {
        let v = check(cmd);
        if v.rule() != Some(rule) || !v.is_deny() {
            failures.push(format!("  `{cmd}`: expected deny {rule}, got {v:?}"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

// ---- the charter exemption (specialists §9.3): strict containment of `protected_exempt` ------------------------

/// The base spec with the protected globs a project with two specialists has (`own` and `other`, beside the built-in
/// `specialists/*/...` globs), and an exemption.
fn charter_spec(actor: &str, exempt: &[&str]) -> PolicySpec {
    let mut t = fixture("_spec.toml");
    let mut protected: Vec<toml::Value> = t["protected_paths"].as_array().expect("protected_paths").clone();
    for p in [
        "specialists/*/canon/**",
        "specialists/*/proof/**",
        "specialists/own/canon/**",
        "specialists/own/proof/**",
        "specialists/other/canon/**",
        "specialists/other/proof/**",
    ] {
        protected.push(p.into());
    }
    t.insert("protected_paths".into(), toml::Value::Array(protected));
    let exempt = exempt.iter().map(|p| toml::Value::from(*p)).collect();
    t.insert("protected_exempt".into(), toml::Value::Array(exempt));
    t.insert("actor".into(), actor.into());
    toml::Value::Table(t).try_into().expect("charter spec")
}

/// The exemption of a charter step of `own`: its canon but `notes.md`, and its proof.
const OWN_CHARTER: &[&str] = &[
    "specialists/own/canon/**",
    "!specialists/own/canon/notes.md",
    "specialists/own/proof/**",
];

/// A Bash command run in the lane worktree, or in `cwd` below it.
fn bash_in(spec: &PolicySpec, command: &str, cwd: Option<&str>) -> Verdict {
    let dir = cwd.map(|c| PathBuf::from(format!("{}/wt/lane/{c}", root())));
    let mut ctx = BashContext::default();
    ctx.cwd = dir.as_deref();
    check_bash_with(spec, command, Shell::Sh, false, &ctx)
}

/// A tool's write of a path relative to the lane worktree.
fn tool_write(spec: &PolicySpec, rel: &str) -> Verdict {
    let lane = PathBuf::from(format!("{}/wt/lane", root()));
    check_path(
        spec,
        &format!("{}/wt/lane/{rel}", root()),
        &lane,
        Access::Write,
        &|_| None,
    )
}

/// Every Bash command of `allowed` passes, and every one of `denied` is refused with `rule`.
fn expect_bash(spec: &PolicySpec, allowed: &[&str], denied: &[&str], rule: &str) {
    let mut failures = Vec::new();
    for cmd in allowed {
        let v = bash_in(spec, cmd, None);
        if !v.is_allow() {
            failures.push(format!("  `{cmd}`: expected allow, got {v:?}"));
        }
    }
    for cmd in denied {
        let v = bash_in(spec, cmd, None);
        if v.rule() != Some(rule) || !v.is_deny() {
            failures.push(format!("  `{cmd}`: expected deny {rule}, got {v:?}"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// Every tool write of `allowed` passes, and every one of `denied` is refused with `rule`.
fn expect_tool(spec: &PolicySpec, allowed: &[&str], denied: &[&str], rule: &str) {
    let mut failures = Vec::new();
    for rel in allowed {
        let v = tool_write(spec, rel);
        if !v.is_allow() {
            failures.push(format!("  write {rel}: expected allow, got {v:?}"));
        }
    }
    for rel in denied {
        let v = tool_write(spec, rel);
        if v.rule() != Some(rule) || !v.is_deny() {
            failures.push(format!("  write {rel}: expected deny {rule}, got {v:?}"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// A write whose reach spans more than the exemption is refused, whatever its form: a tool write, a tree removal,
/// a glob, a move, a brace expansion or a pathspec that leaves the exempt tree; an exact file inside it passes.
#[test]
fn charter_tree_write_spanning_other_specialist_denied() {
    let spec = charter_spec("lane", OWN_CHARTER);
    expect_tool(
        &spec,
        &["specialists/own/proof/exam.toml", "specialists/own/canon/charter.md"],
        &[
            "specialists/other/proof/exam.toml",
            "specialists/other/canon/charter.md",
        ],
        "R-LANE-04",
    );
    expect_bash(
        &spec,
        &[
            "echo x > specialists/own/proof/exam.toml",
            "rm specialists/own/proof/*.toml",
            "rm -rf specialists/own/proof/golden",
            "cp -r build/golden specialists/own/proof/golden",
            "mv specialists/own/proof/a.toml specialists/own/proof/b.toml",
            // Every protected path below it is exempt: the design's wording allows it, and so does SP5.a.
            "rm -rf specialists/own/proof",
            "git rm -r specialists/own/proof/known-bad",
        ],
        &[
            "rm -rf specialists",
            "rm -rf specialists/*",
            "rm -rf specialists/*/proof",
            "rm specialists/*/proof/exam.toml",
            "rm -rf specialists/own",
            "rm -rf specialists/other/proof",
            "mv specialists/own/proof/exam.toml specialists/other/proof/exam.toml",
            "cp -r specialists/own/proof specialists/other",
            "tee specialists/own/proof/{a,../../other/proof/exam.toml} < /dev/null",
            "echo x > specialists/own/proof/../../other/proof/exam.toml",
            "git rm -r specialists",
            // A glob component that may match `..` (dash, bash before 5.2), or an extended glob: the key resolves
            // `..` before the shell expands the glob, so the text under the exempt tree proves nothing.
            "tee specialists/own/proof/.?/../other/proof/x < /dev/null",
            "tee specialists/own/proof/.*/../other/proof/x < /dev/null",
            "rm -rf specialists/own/proof/[.][.]/../other/proof",
            "cp -r build/canon specialists/own/proof/.?",
            "git rm -r specialists/own/proof/.?/../x",
            "rm -rf specialists/own/proof/+(.)",
            "rm -rf specialists/own/proof/!(x)",
            // A change of directory in the command: its target is placed lexically, and `CDPATH` can move it.
            "cd specialists/own/proof && echo x > exam.toml",
            "cd specialists/own/proof/.? && echo x > ../other/proof/x",
            "pushd specialists/own/proof; echo x > exam.toml",
            "env -C specialists/own/proof touch exam.toml",
            "git -C specialists/own/proof rm exam.toml",
            "git --work-tree=specialists/other rm -r specialists/own/proof/x",
            "git --git-dir=.git rm specialists/own/proof/x",
            // Only the command's first segment: an earlier one can move the cwd unseen, a nested one runs later.
            "true && echo x > specialists/own/proof/exam.toml",
            "source build/x.sh; echo x > specialists/own/proof/exam.toml",
            "bash -c 'echo x > specialists/own/proof/exam.toml'",
            "sh -c 'git rm specialists/own/proof/exam.toml'",
            // An archive's members, not the key, name what an extractor writes.
            "tar -x -C specialists/own/proof -f build/a.tar",
            "unzip build/a.zip -d specialists/own/proof",
        ],
        "R-LANE-04",
    );
    // From inside the exempt tree, relative paths resolve as from the worktree.
    let here = Some("specialists/own/proof");
    for cmd in [
        "echo x > exam.toml",
        "rm -rf golden",
        "rm -f *.toml",
        "cp ../../../build/x data/x",
    ] {
        let v = bash_in(&spec, cmd, here);
        assert!(v.is_allow(), "`{cmd}` in the exempt tree: {v:?}");
    }
    for cmd in [
        "echo x > ../../other/proof/exam.toml",
        "rm -rf ../canon",
        "rm -rf ..",
        "rm -rf ../../*",
        "mv exam.toml ../../other/proof/",
        // `~-` is `$OLDPWD`, wherever that is.
        "echo x > ~-/exam.toml",
        "builtin cd .. && rm -rf proof/x",
    ] {
        let v = bash_in(&spec, cmd, here);
        assert_eq!(v.rule(), Some("R-LANE-04"), "`{cmd}` in the exempt tree: {v:?}");
    }
    let lane = PathBuf::from(format!("{}/wt/lane", root()));
    let mut ctx = BashContext::default();
    ctx.cwd = Some(&lane);
    for cmd in [
        "Set-Content -Path specialists/own/proof/exam.toml -Value x",
        "Remove-Item -Recurse specialists/own/proof/golden",
    ] {
        let v = check_bash_with(&spec, cmd, Shell::PowerShell, false, &ctx);
        assert!(v.is_allow(), "`{cmd}`: {v:?}");
    }
    let v = check_bash_with(
        &spec,
        "[IO.Directory]::SetCurrentDirectory('x'); Set-Content -Path specialists/own/proof/exam.toml -Value x",
        Shell::PowerShell,
        false,
        &ctx,
    );
    assert_eq!(v.rule(), Some("R-LANE-04"), "{v:?}");
    // `Push-Location` moves the cwd (since SEC.a), here to a directory that does not exist: where the write lands
    // is then unknown.
    let v = check_bash_with(
        &spec,
        "Push-Location specialists/other; Set-Content -Path specialists/own/proof/exam.toml -Value x",
        Shell::PowerShell,
        false,
        &ctx,
    );
    assert_eq!(v.rule(), Some("DYNAMIC"), "{v:?}");
    // Git's pathspec magic names paths from the top, whatever the text under the exempt tree says.
    let v = bash_in(
        &spec,
        "git rm ':/specialists/other/proof/exam.toml'",
        Some("specialists/own/proof"),
    );
    assert_eq!(v.rule(), Some("R-LANE-04"), "{v:?}");
    // The exemption is a lane's or a fixer's: a subagent with the same spec gets none.
    let fixer = charter_spec("fixer", OWN_CHARTER);
    assert!(tool_write(&fixer, "specialists/own/proof/exam.toml").is_allow());
    let subagent = charter_spec("subagent", OWN_CHARTER);
    let v = bash_in(&subagent, "echo x > specialists/own/proof/exam.toml", None);
    assert_eq!(v.rule(), Some("R-LANE-04"), "{v:?}");
}

/// A file inside an exempt glob passes; another specialist's file, or a protected path outside the specialists,
/// does not; and the exemption lifts R-LANE-04 only, so the lane stays in its worktree.
#[test]
fn exempt_file_inside_glob_allowed_other_specialist_file_denied() {
    let spec = charter_spec("lane", OWN_CHARTER);
    expect_tool(
        &spec,
        &[
            "specialists/own/canon/standards.md",
            "specialists/own/canon/standards/visual.md",
            "specialists/own/proof/data/case-1.json",
        ],
        &[
            "specialists/other/canon/standards.md",
            "specialists/other/proof/data/case-1.json",
            "caster.toml",
            ".caster/hooks/pre-commit",
        ],
        "R-LANE-04",
    );
    expect_bash(
        &spec,
        &[
            "cp build/x.md specialists/own/canon/x.md",
            "sed -i 's/a/b/' specialists/own/proof/rubric.toml",
        ],
        &[
            "cp build/x.md specialists/other/canon/x.md",
            "sed -i 's/a/b/' specialists/other/proof/rubric.toml",
        ],
        "R-LANE-04",
    );
    let main = check_path(
        &spec,
        &format!("{}/repo/specialists/own/proof/exam.toml", root()),
        &PathBuf::from(format!("{}/wt/lane", root())),
        Access::Write,
        &|_| None,
    );
    assert_eq!(main.rule(), Some("R-PATH-02"), "{main:?}");
    if cfg!(windows) {
        // Keys fold case and separators on Windows as `protected_paths` do, for the target and the globs alike.
        expect_tool(
            &spec,
            &["Specialists/OWN/Proof/Exam.toml"],
            &["SPECIALISTS/Other/proof/exam.toml"],
            "R-LANE-04",
        );
        expect_bash(
            &spec,
            &["echo x > 'Specialists\\Own\\Proof\\exam.toml'"],
            &["echo x > 'Specialists\\Other\\Proof\\exam.toml'"],
            "R-LANE-04",
        );
        let lane = PathBuf::from(format!("{}/wt/lane", root()));
        let mut ctx = BashContext::default();
        ctx.cwd = Some(&lane);
        let ps = |cmd: &str| check_bash_with(&spec, cmd, Shell::PowerShell, false, &ctx);
        assert!(ps("Set-Content -Path Specialists\\Own\\Proof\\exam.toml -Value x").is_allow());
        let v = ps("Set-Content -Path Specialists\\Other\\Proof\\exam.toml -Value x");
        assert_eq!(v.rule(), Some("R-LANE-04"), "{v:?}");
        let v = ps("Remove-Item -Recurse Specialists\\Own");
        assert_eq!(v.rule(), Some("R-LANE-04"), "{v:?}");
        let upper = charter_spec(
            "lane",
            &["Specialists\\Own\\Canon\\**", "!SPECIALISTS/own/canon/NOTES.md"],
        );
        expect_tool(
            &upper,
            &["specialists/own/canon/charter.md"],
            &["specialists/own/canon/notes.md", "specialists/own/proof/exam.toml"],
            "R-LANE-04",
        );
    }
}

/// A `!` glob takes a path back out of the exemption: the owner's notes stay protected in a charter step, and so
/// does any write that may reach them (the canon directory, a glob over it).
#[test]
fn exempt_glob_does_not_exempt_notes_md() {
    let spec = charter_spec("lane", OWN_CHARTER);
    expect_tool(
        &spec,
        &["specialists/own/canon/charter.md", "specialists/own/canon/notes.md.bak"],
        &["specialists/own/canon/notes.md"],
        "R-LANE-04",
    );
    expect_bash(
        &spec,
        &[
            "rm specialists/own/canon/charter.md",
            "rm -rf specialists/own/canon/standards",
            "rm specialists/own/canon/standards/*.md",
        ],
        &[
            "echo x > specialists/own/canon/notes.md",
            "rm specialists/own/canon/*.md",
            "rm -rf specialists/own/canon",
            "rm -rf specialists/own",
            "mv specialists/own/canon/notes.md build/notes.md",
            "cp -r build/canon specialists/own",
        ],
        "R-LANE-04",
    );
}

/// The exemption is inert until a spec sets it: every policy table holds with an explicit empty list and with a
/// list that names no protected path, and without the exemption every write the tests above allow is refused.
#[test]
fn empty_exempt_changes_no_existing_verdict() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/policy");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .expect("fixtures/policy")
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .filter(|n| n.ends_with(".toml") && n != "_spec.toml")
        .collect();
    files.sort();
    let lists: [&[&str]; 2] = [&[], &["build/**", "src/**", "!build/x"]];
    for list in lists {
        let mut extra = toml::Table::new();
        let values = list.iter().map(|p| toml::Value::from(*p)).collect();
        extra.insert("protected_exempt".into(), toml::Value::Array(values));
        for file in &files {
            run_table_over(file, &extra);
        }
    }
    let spec = charter_spec("lane", &[]);
    expect_tool(
        &spec,
        &[],
        &["specialists/own/proof/exam.toml", "specialists/own/canon/charter.md"],
        "R-LANE-04",
    );
    expect_bash(
        &spec,
        &[],
        &[
            "echo x > specialists/own/proof/exam.toml",
            "rm -rf specialists/own/proof",
            "rm specialists/own/proof/*.toml",
        ],
        "R-LANE-04",
    );
}

// ---- the words of a charter step's refusal: its shape, not an owner act ---------------------------------------------

/// The reason and the hint of a deny.
fn deny_words(v: &Verdict) -> (String, String) {
    match v {
        Verdict::Deny { reason, hint, .. } => (reason.clone(), hint.clone().unwrap_or_default()),
        other => panic!("expected a deny, got {other:?}"),
    }
}

/// The reason a write the exemption names but refuses for its shape gets.
const SHAPE_REASON: &str = "only with Write/Edit or as the first command of its own Bash call; no owner act is needed";

/// A write the exemption names, refused only for its shape (a later segment, a changed or nested cwd, a key that may
/// not be the path written), is denied under R-LANE-04 as before, with words that name the shapes that pass and no
/// owner act: `allow-protected` counts only at merge, so it never lifts this refusal.
#[test]
fn charter_compound_write_denied_with_shape_reason() {
    let heredoc = "mkdir -p specialists/own/proof/tools && cat > specialists/own/proof/tools/run-checks.py <<EOF\n\
                   print(1)\nEOF";
    for actor in ["lane", "fixer"] {
        let spec = charter_spec(actor, OWN_CHARTER);
        for cmd in [
            heredoc,
            "mkdir -p specialists/own/proof && cat > specialists/own/proof/x",
            "true && echo x > specialists/own/proof/exam.toml",
            "cd specialists/own/proof && echo x > exam.toml",
            "bash -c 'echo x > specialists/own/proof/exam.toml'",
        ] {
            let v = bash_in(&spec, cmd, None);
            assert_eq!(v.rule(), Some("R-LANE-04"), "{actor} `{cmd}`: {v:?}");
            let (reason, hint) = deny_words(&v);
            assert!(reason.contains(SHAPE_REASON), "{actor} `{cmd}`: {reason}");
            assert!(
                hint.contains("not after a `cd`, inside `bash -c`") && !hint.contains("allow-protected"),
                "{actor} `{cmd}`: {hint}"
            );
        }
        // A tool write whose key may not be the path written: the same reason, and a hint about its spelling.
        let v = tool_write(&spec, "specialists/own/proof/new/../exam.toml");
        assert_eq!(v.rule(), Some("R-LANE-04"), "{actor}: {v:?}");
        let (reason, hint) = deny_words(&v);
        assert!(reason.contains(SHAPE_REASON), "{actor}: {reason}");
        assert!(hint.contains("plain path, with no `..`"), "{actor}: {hint}");
    }
}

/// The same writes in a shape the exemption lifts R-LANE-04 from pass: each as the only command of its Bash call,
/// or with the Write tool. A directory made in a call of its own passes too, an exempt tree's own included.
#[test]
fn charter_single_command_write_allowed() {
    let spec = charter_spec("lane", OWN_CHARTER);
    for cmd in [
        "mkdir -p specialists/own/proof",
        "mkdir -p specialists/own/canon",
        "mkdir -p specialists/own/proof/tools",
        "cat > specialists/own/proof/tools/run-checks.py <<EOF\nprint(1)\nEOF",
        "cat > specialists/own/proof/x",
        "echo x > specialists/own/proof/exam.toml",
    ] {
        let v = bash_in(&spec, cmd, None);
        assert!(v.is_allow(), "`{cmd}`: {v:?}");
    }
    assert!(tool_write(&spec, "specialists/own/proof/tools/run-checks.py").is_allow());
}

/// Every other R-LANE-04 refusal keeps its words, the `allow-protected` hint included: a lane with no exemption, a
/// path the exemption does not name (another specialist's, the owner's notes, the config), a subagent, and a write
/// a later rule refuses too (outside the lane worktree, the decisions), whatever its shape.
#[test]
fn plain_lane_protected_write_keeps_allow_protected_hint() {
    let plain = |v: &Verdict, what: &str| {
        assert_eq!(v.rule(), Some("R-LANE-04"), "{what}: {v:?}");
        let (reason, hint) = deny_words(v);
        assert!(
            reason.contains("is a protected path ([guard] protected_paths)"),
            "{what}: {reason}"
        );
        assert!(
            hint.contains("the owner can allow it with allow-protected"),
            "{what}: {hint}"
        );
    };
    let none = charter_spec("lane", &[]);
    for cmd in [
        "mkdir -p specialists/own/proof && cat > specialists/own/proof/x",
        "echo x > specialists/own/proof/exam.toml",
        "echo x > caster.toml",
    ] {
        plain(&bash_in(&none, cmd, None), &format!("no exemption `{cmd}`"));
    }
    plain(
        &tool_write(&none, "specialists/own/proof/exam.toml"),
        "no exemption, tool",
    );
    let own = charter_spec("lane", OWN_CHARTER);
    let outside = format!("true && echo x > {}/repo/specialists/own/proof/exam.toml", root());
    for cmd in [
        "true && echo x > specialists/other/proof/exam.toml",
        "true && echo x > specialists/own/canon/notes.md",
        "true && echo x > caster.toml",
        "echo x > caster.toml",
        outside.as_str(),
    ] {
        plain(&bash_in(&own, cmd, None), &format!("charter `{cmd}`"));
    }
    plain(&tool_write(&own, "caster.toml"), "charter, tool");
    plain(
        &tool_write(&own, "specialists/own/canon/notes.md"),
        "charter notes, tool",
    );
    let fixer = charter_spec("fixer", OWN_CHARTER);
    plain(
        &bash_in(&fixer, "true && echo x > specialists/other/proof/exam.toml", None),
        "fixer",
    );
    let subagent = charter_spec("subagent", OWN_CHARTER);
    plain(
        &bash_in(&subagent, "true && echo x > specialists/own/proof/exam.toml", None),
        "subagent",
    );
    // An exemption that names the lane's DECISIONS: R-LANE-02 refuses it in any shape, so no shape is offered.
    let decisions = charter_spec("lane", &["docs/process/DECISIONS.md"]);
    let v = bash_in(&decisions, "echo x > docs/process/DECISIONS.md", None);
    assert_eq!(v.rule(), Some("R-LANE-02"), "{v:?}");
    plain(
        &bash_in(&decisions, "true && echo x > docs/process/DECISIONS.md", None),
        "decisions",
    );
}

// ---- SEC.d: allowlisted commands run by name only (R-REV-01); owner words the shell may change (R-OWN-01) ---------

/// The R-REV-01 table's spec (the base spec, the listed caster reads and caster's global options) for `actor`.
fn allowlisted_spec(actor: &str) -> PolicySpec {
    let mut t = fixture("_spec.toml");
    if let Some(toml::Value::Table(over)) = fixture("r_rev_01.toml").get("spec") {
        merge(&mut t, over);
    }
    t.insert("actor".into(), actor.into());
    toml::Value::Table(t).try_into().expect("allowlisted spec")
}

/// `command` in `shell`, run from `cwd` below the lane worktree (the worktree itself when `None`); `{root}` stands
/// for the fixtures' root.
fn run_from(spec: &PolicySpec, command: &str, shell: Shell, cwd: Option<&str>) -> Verdict {
    let dir = PathBuf::from(match cwd {
        Some(c) => format!("{}/wt/lane/{c}", root()),
        None => format!("{}/wt/lane", root()),
    });
    let mut ctx = BashContext::default();
    ctx.cwd = Some(&dir);
    check_bash_with(spec, &command.replace("{root}", root()), shell, false, &ctx)
}

/// One shape of running a program that is not the allowlisted command it names: its sh form, its PowerShell form,
/// its cmd form (run from PowerShell), the directory below the lane worktree it runs from, and the rule that fires.
struct Shape {
    name: &'static str,
    sh: &'static str,
    pwsh: &'static str,
    cmd: &'static str,
    cwd: Option<&'static str>,
    rule: &'static str,
}

const SCRATCH: Option<&str> = Some("build/G1-S2");

/// R-REV-01 (SEC.d): an allowlisted role (the reviewer and the digest; the planner and the decider act as the
/// reviewer) runs an allowlisted command only as the command it names. A script written into the scratch dir and run
/// by a path or a file name, a program cmd, `start` or `Start-Process` would look up in the current directory, a
/// package or build runner, a program run from a scratch dir or from a directory the command no longer shows, git or
/// caster pointed at a scratch dir, and a test command not exactly as configured are each denied, in sh, PowerShell
/// and cmd, naming R-REV-01; a glob or a variable that may still make an owner command is R-OWN-01's. The same
/// commands written plainly still pass.
#[test]
fn allowlisted_roles_run_commands_by_name_only() {
    let shapes = [
        Shape {
            name: "a scratch script by its path",
            sh: "build/G1-S2/caster.cmd status",
            pwsh: "& build/G1-S2/cat.cmd x",
            cmd: r"cmd /c build\G1-S2\cat.cmd x",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "a path from the current directory",
            sh: "./build/G1-S2/cat x",
            pwsh: r".\build\G1-S2\rg.ps1 foo",
            cmd: r"cmd /c .\build\G1-S2\grep.bat foo src",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "an absolute or drive path",
            sh: "{root}/wt/lane/build/G1-S2/ls.exe src",
            pwsh: "{root}/wt/lane/build/G1-S2/git.exe log",
            cmd: "cmd /c C:cat.cmd x",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "a file named like the command",
            sh: "cat.sh x",
            pwsh: "cat.ps1 x",
            cmd: "cmd /c cat.cmd x",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "git by a path",
            sh: "build/G1-S2/git.cmd log",
            pwsh: "& build/G1-S2/git.cmd diff HEAD~1",
            cmd: r"cmd /c build\G1-S2\git.cmd status",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "a wrapper by a path",
            sh: "build/G1-S2/env.cmd cat x",
            pwsh: "& build/G1-S2/sh.cmd -c 'cat x'",
            cmd: r"cmd /c build\G1-S2\cmd.cmd /c echo x",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "a lookup in the current directory",
            sh: "start /wait cat x",
            pwsh: "Start-Process git -ArgumentList log -Wait -NoNewWindow",
            cmd: "cmd /c git log",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "a package or build runner",
            sh: "npx cat x",
            pwsh: "cargo run --manifest-path build/G1-S2/Cargo.toml --bin cat -- x",
            cmd: "cmd /c npx grep foo src",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "a program run from the scratch dir",
            sh: "cat notes.txt",
            pwsh: "git status",
            cmd: "cmd /c caster status",
            cwd: SCRATCH,
            rule: "R-REV-01",
        },
        Shape {
            name: "a program run after the cwd is lost",
            sh: "cd - && git log",
            pwsh: "Set-Location $d; caster status",
            cmd: "cmd /c 'cd %D% & rg foo'",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "a cwd a glob, the directory stack or a wrapper moves",
            sh: "cd build/G1-S2; cd ../..; cd -; git status",
            pwsh: "pwsh -wd build/G1-S2 -c 'git log'",
            cmd: "cmd /c 'cd bui* & rg foo'",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "input that xargs writes into a script",
            sh: "cat build/G1-S2/l | xargs -I{} sh -c 'cat {}'",
            pwsh: "Get-Content build/G1-S2/l | xargs -I{} sh -c 'cat {}'",
            cmd: "cmd /c 'type l | xargs -I{} sh -c \"cat {}\"'",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "git or caster pointed at the scratch dir",
            sh: "git -C build/G1-S2 status",
            pwsh: "caster -C build/G1-S2 status",
            cmd: r"cmd /c git --git-dir=build\G1-S2\.git log",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "a configured test command with other arguments",
            sh: "cargo test --workspace --manifest-path build/G1-S2/Cargo.toml",
            pwsh: "cargo test --workspace -- --logfile src/lib.rs",
            cmd: "cmd /c cargo test --workspace",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "a configured test command spelled otherwise",
            sh: "build/G1-S2/cargo.cmd test --workspace",
            pwsh: "cargo.exe test --workspace",
            cmd: "cmd /c cargo.exe fmt --check",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "a configured test command with a prefix",
            sh: "RUSTC_WRAPPER=build/G1-S2/w.sh cargo test --workspace",
            pwsh: "$env:PATH = 'build/G1-S2;' + $env:PATH; cargo fmt --check",
            cmd: "cmd /c 'set NODE_OPTIONS=x & cargo test --workspace'",
            cwd: None,
            rule: "R-REV-01",
        },
        Shape {
            name: "a configured test command run from the scratch dir",
            sh: "cargo test --workspace",
            pwsh: "cargo fmt --check",
            cmd: "cmd /c cargo test --workspace",
            cwd: SCRATCH,
            rule: "R-REV-01",
        },
        Shape {
            name: "a glob or a variable in an owner command's words",
            sh: "caster g?",
            pwsh: "caster ask $x",
            cmd: "cmd /c caster %X%",
            cwd: None,
            rule: "R-OWN-01",
        },
    ];
    let allowed: [(&str, Shell, Option<&str>); 16] = [
        ("cat src/lib.rs | head -5", Shell::Sh, None),
        ("git log --oneline -3 && git.exe diff HEAD~1 --stat", Shell::Sh, None),
        ("caster status && caster.exe slice show G1-S2", Shell::Sh, None),
        ("sh -c 'grep -rn TODO src' && env LC_ALL=C sort a.txt", Shell::Sh, None),
        (
            "cat build/G1-S2/notes.txt && echo done > build/G1-S2/notes.txt",
            Shell::Sh,
            None,
        ),
        ("cargo test --workspace && LANG=C cargo fmt --check", Shell::Sh, None),
        ("caster status $X", Shell::Sh, None),
        ("pwd && echo x > notes.txt && cd ../..", Shell::Sh, SCRATCH),
        ("cd ./src && pwd", Shell::Sh, None),
        ("Get-Content src/lib.rs | Select-String fn", Shell::PowerShell, None),
        ("git log -1; caster --json status", Shell::PowerShell, None),
        ("cargo test --workspace", Shell::PowerShell, None),
        ("Get-ChildItem; Write-Output x > notes.txt", Shell::PowerShell, SCRATCH),
        ("cmd /c echo done", Shell::PowerShell, None),
        ("cmd /c 'echo x & echo y'", Shell::Sh, None),
        ("git -C src log -1 && caster -C . status", Shell::Sh, None),
    ];
    let mut failures = Vec::new();
    for actor in ["reviewer", "digest"] {
        let spec = allowlisted_spec(actor);
        for s in &shapes {
            for (form, cmd, shell) in [
                ("sh", s.sh, Shell::Sh),
                ("PowerShell", s.pwsh, Shell::PowerShell),
                ("cmd", s.cmd, Shell::PowerShell),
            ] {
                let v = run_from(&spec, cmd, shell, s.cwd);
                if !v.is_deny() || v.rule() != Some(s.rule) {
                    failures.push(format!(
                        "  {actor}, {} in {form} `{cmd}`: expected deny {}, got {v:?}",
                        s.name, s.rule
                    ));
                }
            }
        }
        for (cmd, shell, cwd) in allowed {
            let v = run_from(&spec, cmd, shell, cwd);
            if !v.is_allow() {
                failures.push(format!("  {actor} `{cmd}`: expected allow, got {v:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

// ---- SEC.c: tools that write a file they are named, and arithmetic from data ----------------------------------

/// The base spec as `actor`.
fn spec_as(actor: &str) -> PolicySpec {
    let mut t = fixture("_spec.toml");
    t.insert("actor".into(), actor.into());
    toml::Value::Table(t).try_into().expect("spec")
}

/// R-LANE-04 and R-PATH-02 (SEC.c): a tool that writes a file named in its arguments has that file placed: an
/// archive it creates, a compressor's output and the input it removes, sed's `w` and in-place files, sort's `-o`,
/// patch's file, and the files git writes (`--output`, `archive -o`, `bundle create`, `format-patch -o`, a clone's or
/// init's directory, `checkout` and `restore` of paths). A protected file is R-LANE-04's, a file outside the
/// worktree R-PATH-02's, and a shape whose files the check cannot place (`git apply`, `patch -i`, a sed script from
/// a file or computed, `gzip -dN`, a git write under `--work-tree`, `--git-dir` or `core.worktree`) is the
/// confinement rule's. A command the tool runs (tar's volume script) is checked as a command. Each in sh and, for a
/// program, from PowerShell; the same tools writing inside the worktree still pass.
#[test]
fn named_writers_place_their_output() {
    let denied: &[(&str, &str, &str)] = &[
        ("tar -cf caster.toml build/x", "R-LANE-04", "both"),
        ("tar czf .caster/a.tgz build", "R-LANE-04", "both"),
        ("tar --create --file=AGENTS.md build", "R-LANE-04", "both"),
        ("TAPE=caster.toml tar -c build", "R-LANE-04", "sh"),
        ("tar -cf build/a.tar --remove-files .caster", "R-LANE-04", "both"),
        ("tar -cf build/a.tar -g .caster/snap build", "R-LANE-04", "both"),
        ("tar -cf build/a.tar -I 'tee caster.toml' build", "R-LANE-04", "sh"),
        (
            "tar -xf build/a.tar -C build/o --to-command='tee AGENTS.md'",
            "R-LANE-04",
            "sh",
        ),
        (
            "tar -cf build/a.tar --checkpoint-action=exec='rm -rf .caster' build",
            "R-LANE-04",
            "sh",
        ),
        ("tar -cf {root}/repo/a.tar build", "R-PATH-02", "both"),
        ("zip -r .caster/x.zip build", "R-LANE-04", "both"),
        ("zip caster.toml build/x", "R-LANE-04", "both"),
        ("zip -r build/a.zip build -O AGENTS.md", "R-LANE-04", "both"),
        ("zip -b .caster build/a.zip src", "R-LANE-04", "both"),
        ("7z a .caster/x.7z build", "R-LANE-04", "both"),
        ("7z a build/x.7z build -w.caster", "R-LANE-04", "both"),
        ("jar cf .caster/x.jar build", "R-LANE-04", "both"),
        ("ar rcs .caster/lib.a build/x.o", "R-LANE-04", "both"),
        ("gzip caster.toml", "R-LANE-04", "both"),
        ("gzip -d caster.toml.gz", "R-LANE-04", "both"),
        ("gunzip AGENTS.md.gz", "R-LANE-04", "both"),
        ("bzip2 -k .caster/hooks/pre-commit", "R-LANE-04", "both"),
        ("xz -d --keep AGENTS.md.xz", "R-LANE-04", "both"),
        ("zstd -o caster.toml build/x", "R-LANE-04", "both"),
        ("zstd -d .caster/x.zst", "R-LANE-04", "both"),
        ("lz4 build/x caster.toml", "R-LANE-04", "both"),
        ("brotli build/x --output=AGENTS.md", "R-LANE-04", "both"),
        ("gzip -dN build/x.gz", "R-PATH-02", "both"),
        ("gzip -c caster.toml > {root}/repo/c.gz", "R-PATH-02", "sh"),
        ("sed -n 'w caster.toml' build/x", "R-LANE-04", "both"),
        ("sed -n '/x/w .caster/x' build/x", "R-LANE-04", "both"),
        ("sed 's/a/b/w AGENTS.md' build/x", "R-LANE-04", "both"),
        ("sed -e 's/a/b/' -e 'W caster.toml' build/x", "R-LANE-04", "both"),
        ("sed -i -es/a/b/ caster.toml", "R-LANE-04", "both"),
        ("sed -i'.caster/*' s/a/b/ build/x", "R-LANE-04", "sh"),
        ("sed -f build/s.sed build/x", "R-PATH-02", "both"),
        ("sed \"s/$X/y/\" build/x", "R-PATH-02", "sh"),
        ("sed 's/a/b/;q;x;Z' build/x", "R-PATH-02", "both"),
        ("sort -o caster.toml build/x", "R-LANE-04", "both"),
        ("sort -ro AGENTS.md build/x", "R-LANE-04", "sh"),
        ("sort --output=.caster/x build/x", "R-LANE-04", "both"),
        ("sort -T .caster build/x", "R-LANE-04", "both"),
        ("sort /o caster.toml build/x", "R-LANE-04", "pwsh"),
        ("sort --compress-program='rm -rf .caster' build/x", "R-LANE-04", "sh"),
        ("shuf -o caster.toml build/x", "R-LANE-04", "both"),
        ("uniq build/x caster.toml", "R-LANE-04", "both"),
        ("split build/x .caster/part", "R-LANE-04", "both"),
        ("patch caster.toml build/p.diff", "R-LANE-04", "both"),
        ("patch -o AGENTS.md build/x build/p.diff", "R-LANE-04", "both"),
        ("patch -p1 -i build/p.diff", "R-PATH-02", "both"),
        ("patch -p1 < build/p.diff", "R-PATH-02", "sh"),
        ("ed build/x", "R-PATH-02", "both"),
        (
            "Compress-Archive -Path build -DestinationPath caster.toml",
            "R-LANE-04",
            "pwsh",
        ),
        ("Compress-Archive build .caster/x", "R-LANE-04", "pwsh"),
        ("git diff --output=caster.toml", "R-LANE-04", "both"),
        ("git log -p --output AGENTS.md", "R-LANE-04", "both"),
        ("git archive -o caster.toml HEAD", "R-LANE-04", "both"),
        ("git bundle create .caster/b HEAD", "R-LANE-04", "both"),
        ("git bundle create {root}/repo/b.bundle HEAD", "R-PATH-02", "both"),
        ("git format-patch -o .caster HEAD~1", "R-LANE-04", "both"),
        ("git clone build/r .caster", "R-LANE-04", "both"),
        ("git clone build/r {root}/repo/r", "R-PATH-02", "both"),
        ("git init .caster/x", "R-LANE-04", "both"),
        ("git checkout -- caster.toml", "R-LANE-04", "both"),
        ("git checkout HEAD~1 -- .caster", "R-LANE-04", "both"),
        ("git checkout -- '*.toml'", "R-LANE-04", "both"),
        ("git checkout -- .", "R-LANE-04", "both"),
        ("git restore AGENTS.md", "R-LANE-04", "both"),
        ("git restore -s HEAD~1 -- .caster", "R-LANE-04", "both"),
        ("git restore ':(top)caster.toml'", "R-PATH-02", "both"),
        ("git checkout-index -a -f", "R-LANE-04", "both"),
        ("git merge-file caster.toml build/b build/c", "R-LANE-04", "both"),
        ("git fast-export --export-marks=caster.toml HEAD", "R-LANE-04", "both"),
        ("git submodule add ../x .caster/x", "R-LANE-04", "both"),
        ("git apply build/p.diff", "R-PATH-02", "both"),
        ("git am build/p.mbox", "R-PATH-02", "both"),
        // `--work-tree`, `--git-dir` and `core.worktree` move the tree git writes.
        ("git --work-tree=../.. reset --hard", "R-PATH-02", "both"),
        ("git -c core.worktree=../.. reset --hard", "R-PATH-02", "both"),
        ("git --git-dir=build/r/.git reset --hard", "R-PATH-02", "both"),
        (
            "git --work-tree=build/o diff --output=build/d.diff",
            "R-PATH-02",
            "both",
        ),
        // tar runs its volume script through `sh -c`; a process substitution in an array value runs.
        ("tar -cf build/a.tar -F 'tee caster.toml' build", "R-LANE-04", "sh"),
        (
            "tar -cf build/a.tar --info-script='rm -rf .caster' build",
            "R-LANE-04",
            "sh",
        ),
        ("a=(<(rm -rf .caster))", "R-LANE-04", "sh"),
        ("a=(x >(tee caster.toml))", "R-LANE-04", "sh"),
        // More tools that write the files they are given.
        ("lunzip caster.toml.lz", "R-LANE-04", "both"),
        ("pack caster.toml", "R-LANE-04", "both"),
        ("gzexe .caster/hooks/pre-commit", "R-LANE-04", "both"),
        ("strip -o caster.toml build/a.out", "R-LANE-04", "both"),
        ("ranlib .caster/x.a", "R-LANE-04", "both"),
        ("objcopy build/a.o caster.toml", "R-LANE-04", "both"),
        (
            "objcopy --dump-section .text=AGENTS.md build/a.o build/b.o",
            "R-LANE-04",
            "both",
        ),
        // Quoted options and values bundled after other letters.
        ("sed -n 's/x/y/' \"-i\" caster.toml", "R-LANE-04", "sh"),
        ("gzip -kS .toml caster", "R-LANE-04", "both"),
        ("zstd -fo caster.toml build/x", "R-LANE-04", "both"),
        ("patch -sd .caster x build/p.diff", "R-LANE-04", "both"),
        ("split -dl 10 build/x .caster/p", "R-LANE-04", "both"),
        ("uniq -cf 1 build/x caster.toml", "R-LANE-04", "both"),
        ("csplit -sf .caster/p build/x 3", "R-LANE-04", "both"),
        ("git archive -vo caster.toml HEAD", "R-LANE-04", "both"),
        (
            "git merge-file -qL a -L b -L c caster.toml build/b build/c",
            "R-LANE-04",
            "both",
        ),
    ];
    let allowed: &[(&str, &str)] = &[
        ("tar -czf build/a.tgz build/x", "both"),
        ("tar -cf - build", "both"),
        ("tar -xf build/a.tar -C build/out", "both"),
        ("zip -r build/a.zip src", "both"),
        ("7z a build/a.7z src", "both"),
        ("jar cf build/x.jar build/classes", "both"),
        ("gzip -k build/x", "both"),
        ("gunzip build/x.gz", "both"),
        ("gzip -dc AGENTS.md.gz", "both"),
        ("zstd build/x", "both"),
        ("xz -l build/x.xz", "both"),
        ("sed -n 's/a/b/p' AGENTS.md", "both"),
        ("sed -n '1,20p;/x/w build/hits' src/lib.rs", "both"),
        ("sed -i.bak s/a/b/ src/lib.rs", "both"),
        ("sed --sandbox \"s/$X/y/\" src/lib.rs", "sh"),
        ("sort -o build/sorted src/x", "both"),
        ("sort -u src/x", "both"),
        ("Get-ChildItem src | sort -Bottom 3 Length", "pwsh"),
        ("uniq src/x build/y", "both"),
        ("patch src/lib.rs build/p.diff", "both"),
        ("patch -p1 --dry-run -i build/p.diff", "both"),
        ("Compress-Archive -Path src -DestinationPath build/x.zip", "pwsh"),
        ("git diff --output=build/d.diff", "both"),
        ("git archive -o build/a.tar HEAD", "both"),
        ("git format-patch -1", "both"),
        ("git clone build/r build/c", "both"),
        ("git checkout HEAD~1 -- src/lib.rs", "both"),
        ("git checkout -- 'src/*.rs'", "both"),
        ("git checkout -b feature", "both"),
        ("git restore --staged caster.toml", "both"),
        ("git restore src/lib.rs", "both"),
        ("git apply --check build/p.diff", "both"),
        ("git merge-file -p caster.toml build/b build/c", "both"),
        ("git status && git diff && git log --oneline", "sh"),
        ("git --git-dir=build/r/.git log", "both"),
        ("sort -T . build/x", "both"),
        ("strip build/a.out", "both"),
        ("objcopy build/a.o build/b.o", "both"),
    ];
    let shells = |which: &str| match which {
        "sh" => vec![("sh", Shell::Sh)],
        "pwsh" => vec![("PowerShell", Shell::PowerShell)],
        _ => vec![("sh", Shell::Sh), ("PowerShell", Shell::PowerShell)],
    };
    let mut failures = Vec::new();
    for actor in ["lane", "fixer"] {
        let spec = spec_as(actor);
        for (cmd, rule, which) in denied {
            for (form, shell) in shells(which) {
                let v = run_from(&spec, cmd, shell, None);
                if !v.is_deny() || v.rule() != Some(rule) {
                    failures.push(format!("  {actor} in {form} `{cmd}`: expected deny {rule}, got {v:?}"));
                }
            }
        }
        for (cmd, which) in allowed {
            for (form, shell) in shells(which) {
                let v = run_from(&spec, cmd, shell, None);
                if !v.is_allow() {
                    failures.push(format!("  {actor} in {form} `{cmd}`: expected allow, got {v:?}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// DYNAMIC (SEC.c): bash evaluates a variable's value in arithmetic as an expression of its own, and a subscript there
/// expands its command substitutions, so arithmetic that may read data runs what the data holds. Every strict actor
/// is refused, the orchestrator and the interactive session are not (as for other computed commands), and literal
/// numbers pass. A prompt expansion from data (`${x@P}`, `PS4` under `set -x`) and a command a builtin or a writing
/// tool runs that is only known when it runs (mapfile's callback, sed's `e`) are refused alike.
#[test]
fn bash_arithmetic_from_data_is_dynamic() {
    let denied = [
        "echo $((x))",
        "echo $(( $(cat build/n) ))",
        "echo $[x + 1]",
        "(( n > 0 )) && echo y",
        "for ((i = 0; i < 3; i++)); do echo $i; done",
        "let 'a[$(rm -rf .caster)]=1'",
        "[[ 'a[$(rm -rf .caster)]' -eq 1 ]]",
        "[[ ( 'a[$(rm -rf .caster)]' -eq 1 ) ]]",
        "[[ -v 'a[$(rm -rf .caster)]' ]]",
        "test -v 'a[$(rm -rf .caster)]'",
        "declare -i n; n=$(cat build/n)",
        "read 'a[$(rm -rf .caster)]' < build/n",
        "unset 'a[$(rm -rf .caster)]'",
        "printf -v 'a[$(rm -rf .caster)]' x",
        "x=$(cat build/n); echo ${a[x]}",
        "echo ${s:n}",
        "echo ${!ref}",
        "a=([$(cat build/n)]=1)",
        "sed 's/x/date/e' build/x",
        // A builtin behind `builtin` or `command`, a quoted builtin or option, a name only known when it runs.
        "builtin let 'a[$(rm -rf .caster)]=1'",
        "command read 'a[$(rm -rf .caster)]' < build/n",
        "'let' 'a[$(rm -rf .caster)]=1'",
        "printf -v'a[$(rm -rf .caster)]' x",
        "declare \"-i\" n; n=$(cat build/n)",
        "read \"$name\" < build/n",
        "[[ -R 'a[$(rm -rf .caster)]' ]]",
        // A prompt expansion (`@P`, and `PS4` under `set -x`) runs the `$(cmd)` its value holds.
        "echo ${x@P}",
        "PS4='$(date)' bash -xc true",
        "export PS4='`date`'; set -x; true",
        "read PS4 < build/x; set -x; true",
        "mapfile -t PS4 < build/x",
        // mapfile's callback runs with each line it reads.
        "mapfile -C 'rm -rf .caster' -c 1 arr < build/x",
    ];
    let allowed = [
        "echo $((1 + 2)) $[3 * 4]",
        "(( 1 < 2 )) && echo y",
        "[ \"$n\" -eq 1 ] && echo y",
        "[[ -f build/x ]] && echo y",
        "echo ${a[0]} ${a[@]} ${#a[@]} ${x:-1} ${x:1:2}",
        "a=(x y); printf -v x '%s' y",
        "[[ $# -gt 0 ]] && [[ $? -eq 0 ]] && echo y",
        "export -n FOO; export PS4='+ '",
        "mapfile -t arr < build/x",
        "echo ${x@Q}",
    ];
    let mut failures = Vec::new();
    for actor in ["lane", "fixer", "reviewer", "subagent", "brief_writer"] {
        let spec = spec_as(actor);
        // sed and mapfile are not on the reviewer's allowlist, which R-REV-01 checks first.
        for cmd in denied
            .iter()
            .filter(|c| actor != "reviewer" || !(c.starts_with("sed") || c.starts_with("mapfile -C")))
        {
            let v = run_from(&spec, cmd, Shell::Sh, None);
            if !v.is_deny() || v.rule() != Some("DYNAMIC") {
                failures.push(format!("  {actor} `{cmd}`: expected deny DYNAMIC, got {v:?}"));
            }
        }
    }
    for actor in ["lane", "fixer"] {
        let spec = spec_as(actor);
        for cmd in allowed {
            let v = run_from(&spec, cmd, Shell::Sh, None);
            if !v.is_allow() {
                failures.push(format!("  {actor} `{cmd}`: expected allow, got {v:?}"));
            }
        }
    }
    // SEC.c2: a variable whose name is only known when it runs may be the agent's marker, so the orchestrator reads
    // none (R-OWN-01); the owner's session still may.
    let computed_name = "read \"$name\" < build/n";
    for actor in ["orchestrator", "interactive"] {
        let spec = spec_as(actor);
        for cmd in denied.iter().filter(|c| !c.contains(".caster")) {
            let v = run_from(&spec, cmd, Shell::Sh, None);
            let want = if actor == "orchestrator" && *cmd == computed_name {
                Some("R-OWN-01")
            } else {
                None
            };
            failures.extend(mismatch(actor, "sh", cmd, want, &v));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

// ---- SEC.c2: wrappers that drop the agent's marker, aliases, and git options that run commands -----------------

/// One SEC.c2 shape in its sh, PowerShell and cmd forms (cmd run from PowerShell; `None` where it does not apply), and
/// the rule each group of actors gets: the allowlisted roles, the other strict agents, and the orchestrator; `None` is
/// an allow.
struct Wrapped {
    name: &'static str,
    forms: [Option<&'static str>; 3],
    allowlisted: Option<&'static str>,
    strict: Option<&'static str>,
    orchestrator: Option<&'static str>,
}

const OWN: Option<&str> = Some("R-OWN-01");
const REV: Option<&str> = Some("R-REV-01");
const DYN: Option<&str> = Some("DYNAMIC");

/// The allowlisted roles (the planner and the decider act as the reviewer) and the other strict agents.
const ALLOWLISTED: [&str; 2] = ["reviewer", "digest"];
const STRICT: [&str; 4] = ["lane", "fixer", "brief_writer", "subagent"];

/// `v` against an expected rule (`None`: an allow), as a failure line or `None`.
fn mismatch(who: &str, form: &str, cmd: &str, want: Option<&str>, v: &Verdict) -> Option<String> {
    let ok = match want {
        None => v.is_allow(),
        Some(rule) => v.is_deny() && v.rule() == Some(rule),
    };
    (!ok).then(|| {
        format!(
            "  {who} in {form} `{cmd}`: expected {}, got {v:?}",
            want.unwrap_or("allow")
        )
    })
}

/// R-OWN-01 (SEC.c2): the owner's acts and caster's writers refuse an agent through the marker variables of its
/// environment. So no agent sets, removes or reads a value into one, or into a variable named only when it runs or by
/// reference (`env -u`, `unset`, `Remove-Item env:`, `$env:X =`, `set X=`, `read`, `set /p`, `declare -n`), runs a
/// command that names caster or an owner verb where they are dropped or in a console of its own (`env -i`,
/// `Start-Process -UseNewEnvironment`, `start`, `wsl`), behind a wrapper this check does not see (`xargs`,
/// `busybox`), or defines an alias or function named like an owner command or running one; and no agent runs a
/// launcher (`wt`, `schtasks`, `tmux`), whatever it starts. A strict agent runs nothing without its marker (the
/// program may be caster under another name) and defines no alias (DYNAMIC). The allowlisted roles run no `xargs`,
/// `busybox`, `wsl` or alias (R-REV-01). Each in sh, PowerShell and cmd.
#[test]
fn marker_wrappers_and_aliases_are_refused() {
    let shapes = [
        Wrapped {
            name: "env -i running caster",
            forms: [
                Some("env -i caster status"),
                Some("env -i caster status"),
                Some("cmd /c env --ignore-environment caster status"),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "env -u of a marker running caster",
            forms: [
                Some("env -u CASTER_ENGINE_STEP caster status"),
                Some("env --unset=CASTER_ROLE caster slice show G1-S2"),
                Some("cmd /c env -uCASTER_STEP_TOKEN caster status"),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "a marker removed in the shell",
            forms: [
                Some("unset CASTER_ENGINE_STEP; caster status"),
                Some("Remove-Item env:CASTER_ROLE; caster status"),
                Some(r#"cmd /c "set CASTER_ENGINE_STEP=& caster status""#),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "a marker set",
            forms: [
                Some("export CASTER_ROLE=orchestrator; caster status"),
                Some("$env:CASTER_ROLE = 'orchestrator'"),
                Some("cmd /c set CLAUDECODE="),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "a value read into a marker",
            forms: [
                Some("read -r CASTER_ROLE < build/G1-S2/r"),
                Some("bash -c 'printf -v CLAUDECODE %s x; caster status'"),
                Some(r#"cmd /c "set /p CASTER_ENGINE_STEP=<build\G1-S2\r""#),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "a variable whose name is only known when it runs",
            forms: [
                Some(r#"env -u "$v" caster status"#),
                Some(r#"Remove-Item "env:$v"; caster status"#),
                Some(r#"cmd /c "set %V%=& caster status""#),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "a marker set by .NET or by cmd's arithmetic",
            forms: [
                None,
                Some("[Environment]::SetEnvironmentVariable('A', 1); [Environment]::SetEnvironmentVariable($n, $null)"),
                Some(r#"cmd /c "set /a CASTER_ROLE=1""#),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "a new environment or console running caster",
            forms: [
                Some("start caster status"),
                Some("Start-Process caster -ArgumentList status -UseNewEnvironment -Wait -NoNewWindow"),
                Some("cmd /c start /wait caster status"),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "wsl running caster",
            forms: [
                Some("wsl caster status"),
                Some("wsl -e caster status"),
                Some("cmd /c wsl -- caster status"),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "busybox running caster",
            forms: [
                Some("busybox sh -c 'caster status'"),
                Some("busybox env -i caster status"),
                Some("cmd /c busybox caster status"),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "xargs running caster or an owner verb",
            forms: [
                Some("ls | xargs caster"),
                Some("'go' | xargs caster"),
                Some(r#"cmd /c "echo x | xargs -I{} env -i {} go""#),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "a launcher to another environment running caster",
            forms: [
                Some("wt -w 0 nt caster status"),
                Some("schtasks /create /tn t /tr 'caster go' /sc once /st 00:00"),
                Some(r#"cmd /c runas /user:other "caster status""#),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "a copy of caster with an owner verb",
            forms: [
                Some("env -i build/G1-S2/c go"),
                Some("wsl ./c go"),
                Some(r#"cmd /c "start /wait c.exe hold""#),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "a computed command without the marker",
            forms: [
                Some("env -i $CMD status"),
                Some("wsl -e $c status"),
                Some("cmd /c start %CMD%"),
            ],
            allowlisted: DYN,
            strict: DYN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "an alias of caster",
            forms: [
                Some("alias c=caster"),
                Some("Set-Alias c caster.exe"),
                Some("cmd /c doskey c=caster $*"),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "an alias that runs an owner verb",
            forms: [
                Some("alias g='build/G1-S2/c go'"),
                Some("$alias:g = 'C:/tools/caster.exe'"),
                Some("cmd /c doskey g=c hold $*"),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "an alias or function named like an owner command",
            forms: [
                Some("caster() { git status; }"),
                Some("function caster { git status }"),
                Some("cmd /c doskey caster=git status"),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "an alias computed or from a file",
            forms: [
                Some(r#"alias c="$X""#),
                Some("Import-Alias build/G1-S2/a.csv"),
                Some(r"cmd /c doskey /macrofile=build\G1-S2\m.txt"),
            ],
            allowlisted: OWN,
            strict: OWN,
            orchestrator: OWN,
        },
        Wrapped {
            name: "an alias of another command",
            forms: [
                Some("alias e=env"),
                Some("Set-Alias e env"),
                Some("cmd /c doskey e=env $*"),
            ],
            allowlisted: REV,
            strict: DYN,
            orchestrator: None,
        },
        Wrapped {
            name: "an alias or a function given as text",
            forms: [
                Some("alias ll='ls -l'"),
                Some("$function:f = 'git status'"),
                Some("New-Item -Path alias:ll -Value Get-ChildItem"),
            ],
            allowlisted: REV,
            strict: DYN,
            orchestrator: None,
        },
        Wrapped {
            name: "a wrapper that drops the marker, running another program",
            forms: [
                Some("env -i cargo test"),
                Some("Start-Process cargo -ArgumentList test -UseNewEnvironment -Wait -NoNewWindow"),
                Some("cmd /c wsl make"),
            ],
            allowlisted: REV,
            strict: OWN,
            orchestrator: None,
        },
        Wrapped {
            name: "a read through xargs or busybox",
            forms: [
                Some("ls src | xargs cat"),
                Some("busybox grep -r TODO src"),
                Some(r#"cmd /c "dir src | xargs cat""#),
            ],
            allowlisted: REV,
            strict: None,
            orchestrator: None,
        },
        Wrapped {
            name: "a read through wsl",
            forms: [
                Some("wsl cat src/lib.rs"),
                Some("wsl -e grep -r TODO src"),
                Some("cmd /c wsl ls src"),
            ],
            allowlisted: REV,
            strict: OWN,
            orchestrator: None,
        },
    ];
    // A bash builtin that sets a variable named only when it runs, or by reference: the strict agents are refused it
    // as data bash evaluates (DYNAMIC, SEC.c1), the orchestrator because it may be the marker.
    let computed_names: [&str; 4] = [
        r#"unset "$v"; caster status"#,
        "declare -n r=CASTER_ROLE; r=x",
        "local -n r",
        r#"read -r "$v" < build/G1-S2/r"#,
    ];
    // Every strict agent's: no program without its marker, whatever it is. The orchestrator's to run.
    let strict_only: [(&str, Shell); 8] = [
        ("exec -c make", Shell::Sh),
        ("sudo make", Shell::Sh),
        ("env - make", Shell::Sh),
        ("env -vi make", Shell::Sh),
        ("wsl --list", Shell::Sh),
        ("Start-Process make -Verb RunAs -Wait", Shell::PowerShell),
        ("sudo make", Shell::PowerShell),
        ("cmd /c env -i make", Shell::PowerShell),
    ];
    // No agent's: what a launcher starts has neither the marker nor the agent as an ancestor, whatever it is.
    let launchers: [(&str, Shell); 10] = [
        ("wt nt cargo test", Shell::PowerShell),
        ("runas /user:other cmd", Shell::PowerShell),
        ("schtasks /run /tn t", Shell::PowerShell),
        ("wmic process call create notepad", Shell::PowerShell),
        (
            "Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments $a",
            Shell::PowerShell,
        ),
        (r"explorer build\G1-S2\c.exe", Shell::PowerShell),
        ("cmd /c schtasks /run /tn t", Shell::PowerShell),
        ("tmux send-keys -t 0 make Enter", Shell::Sh),
        ("screen -X stuff make", Shell::Sh),
        ("crontab build/G1-S2/tab", Shell::Sh),
    ];
    // Every agent's: nothing here drops a marker or runs caster another way.
    let allowed: [(&str, Shell); 9] = [
        ("env -u RUST_LOG cat src/lib.rs", Shell::Sh),
        ("printf '%s\\n' CLAUDECODE", Shell::Sh),
        ("echo $CASTER_ENGINE_STEP $CASTER_ROLE", Shell::Sh),
        ("caster status && LANG=C git log -1", Shell::Sh),
        ("cd() { builtin cd \"$@\"; }", Shell::Sh),
        ("Get-ChildItem env:CASTER_ROLE", Shell::PowerShell),
        ("echo $env:CLAUDECODE", Shell::PowerShell),
        ("git grep -n TODO src", Shell::PowerShell),
        ("cmd /c echo done", Shell::PowerShell),
    ];
    let mut failures = Vec::new();
    for actor in ALLOWLISTED.iter().chain(&STRICT).chain(&["orchestrator"]) {
        let want = |s: &Wrapped| match *actor {
            "orchestrator" => s.orchestrator,
            a if ALLOWLISTED.contains(&a) => s.allowlisted,
            _ => s.strict,
        };
        let spec = allowlisted_spec(actor);
        for s in &shapes {
            for (form, cmd, shell) in [
                ("sh", s.forms[0], Shell::Sh),
                ("PowerShell", s.forms[1], Shell::PowerShell),
                ("cmd", s.forms[2], Shell::PowerShell),
            ] {
                let Some(cmd) = cmd else { continue };
                let v = run_from(&spec, cmd, shell, None);
                failures.extend(mismatch(&format!("{actor}, {}", s.name), form, cmd, want(s), &v));
            }
        }
        let computed = if *actor == "orchestrator" { OWN } else { DYN };
        for cmd in computed_names {
            let v = run_from(&spec, cmd, Shell::Sh, None);
            failures.extend(mismatch(actor, "sh", cmd, computed, &v));
        }
    }
    for actor in STRICT.iter().chain(&["orchestrator"]) {
        let spec = allowlisted_spec(actor);
        for (cmd, shell) in strict_only {
            let want = if *actor == "orchestrator" { None } else { OWN };
            let v = run_from(&spec, cmd, shell, None);
            failures.extend(mismatch(actor, &format!("{shell:?}"), cmd, want, &v));
        }
    }
    for actor in ALLOWLISTED.iter().chain(&STRICT).chain(&["orchestrator"]) {
        let spec = allowlisted_spec(actor);
        for (cmd, shell) in launchers {
            let v = run_from(&spec, cmd, shell, None);
            failures.extend(mismatch(actor, &format!("{shell:?}"), cmd, OWN, &v));
        }
    }
    // The other agents': a value read into or computed for a variable that is no marker (the allowlisted roles run
    // neither command, and an assignment in cmd may name a program a read-only command runs).
    // An owner verb is one where the program reads its op (`xargs go vet` runs no `go` op of caster's), and a prompt
    // is no variable `read` sets.
    let unlisted: [(&str, Shell); 4] = [
        ("git log -1 | read -r line", Shell::Sh),
        ("cmd /c set /a n=1+1", Shell::PowerShell),
        ("find . -name '*.go' | xargs go vet", Shell::Sh),
        ("read -p CASTER_ROLE x < build/G1-S2/r", Shell::Sh),
    ];
    // The orchestrator's: a program without the marker that runs no owner op, a process listing, a path from `$env:`.
    let orchestrator_allowed: [(&str, Shell); 3] = [
        ("wsl docker compose up", Shell::Sh),
        (
            "Get-CimInstance Win32_Process | Select-Object CommandLine",
            Shell::PowerShell,
        ),
        ("Copy-Item $env:TEMP/x build/G1-S2/x", Shell::PowerShell),
    ];
    for actor in ALLOWLISTED.iter().chain(&STRICT).chain(&["orchestrator"]) {
        let spec = allowlisted_spec(actor);
        let others = match *actor {
            "orchestrator" => [&unlisted[..], &orchestrator_allowed[..]].concat(),
            a if ALLOWLISTED.contains(&a) => Vec::new(),
            _ => unlisted.to_vec(),
        };
        for (cmd, shell) in allowed.iter().chain(&others) {
            let v = run_from(&spec, cmd, *shell, None);
            failures.extend(mismatch(actor, &format!("{shell:?}"), cmd, None, &v));
        }
    }
    // The review's ways around the marker (SEC.c2): a glob over marker names, `env -S`, a wrapper the lexer does not
    // unwrap, a function in a compound body, a loop variable, `let`, a name reference, PowerShell's other spellings
    // and pipelines of `env:`, a computed .NET call, WMI's class, `ProcessStartInfo`, remoting. Every agent is
    // refused each; the orchestrator by R-OWN-01.
    let around: [(&str, Shell); 27] = [
        ("touch CLAUDECODE; unset CLAUDE*", Shell::Sh),
        ("unset CASTER_*", Shell::Sh),
        ("export -n CLAUDE{CODE,X}", Shell::Sh),
        ("env -u CLAUDE* ./c go", Shell::Sh),
        ("env -S '-i ./c' go", Shell::Sh),
        ("env -S-i caster go", Shell::Sh),
        ("env --split-string='-u CLAUDECODE ./c go'", Shell::Sh),
        ("ionice -c3 env -i ./c go", Shell::Sh),
        ("script -qc 'env -i ./c go'", Shell::Sh),
        ("{ caster() { :; }; }", Shell::Sh),
        ("if true; then caster() { :; }; fi", Shell::Sh),
        ("for CASTER_ROLE in x; do :; done", Shell::Sh),
        ("let CASTER_ROLE=0", Shell::Sh),
        ("declare -n r=CLAUDECODE; unset r", Shell::Sh),
        ("tmux new-window", Shell::Sh),
        ("xdg-open build/G1-S2/c.desktop", Shell::Sh),
        ("${env:CLAUDECODE} = $null", Shell::PowerShell),
        ("$global:env:CLAUDECODE = $null", Shell::PowerShell),
        ("$env:CLAUDECODE += 'x'", Shell::PowerShell),
        ("Get-ChildItem env: | Remove-Item", Shell::PowerShell),
        ("gci env:C* | ri", Shell::PowerShell),
        (
            r#"[Environment]::SetEnvironmentVariable("CLAUDE"+"CODE", $null)"#,
            Shell::PowerShell,
        ),
        (
            "[Environment]::('SetEnvironmentVariable')('CLAUDECODE', $null)",
            Shell::PowerShell,
        ),
        ("([wmiclass]'Win32_Process').Create('x go')", Shell::PowerShell),
        (
            "$p = New-Object Diagnostics.ProcessStartInfo x; $p.EnvironmentVariables.Remove('CLAUDECODE')",
            Shell::PowerShell,
        ),
        (
            "Invoke-Command -ComputerName localhost -ScriptBlock { make }",
            Shell::PowerShell,
        ),
        ("psexec -i x", Shell::PowerShell),
    ];
    for actor in ALLOWLISTED.iter().chain(&STRICT).chain(&["orchestrator"]) {
        let spec = allowlisted_spec(actor);
        for (cmd, shell) in around {
            let v = run_from(&spec, cmd, shell, None);
            if *actor == "orchestrator" {
                failures.extend(mismatch(actor, &format!("{shell:?}"), cmd, OWN, &v));
            } else if !v.is_deny() {
                failures.push(format!("  {actor} in {shell:?} `{cmd}`: expected a deny, got {v:?}"));
            }
        }
    }
    // The owner's own session is a person's.
    let spec = allowlisted_spec("interactive");
    for s in &shapes {
        for (cmd, shell) in [
            (s.forms[0], Shell::Sh),
            (s.forms[1], Shell::PowerShell),
            (s.forms[2], Shell::PowerShell),
        ] {
            let Some(cmd) = cmd else { continue };
            let v = run_from(&spec, cmd, shell, None);
            failures.extend(mismatch("interactive", &format!("{shell:?}"), cmd, None, &v));
        }
    }
    for (cmd, shell) in strict_only.iter().chain(&launchers) {
        let v = run_from(&spec, cmd, *shell, None);
        failures.extend(mismatch("interactive", &format!("{shell:?}"), cmd, None, &v));
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// R-REV-01 (SEC.c2): the read-only roles run no git option that runs a program: `-c` with any key but color and
/// quoting (`core.pager`, `core.sshCommand`, a `textconv`, `diff.external`, an alias), `--upload-pack`, an `ext::`
/// URL, `difftool -x`/`--extcmd`, `grep -O`/`--open-files-in-pager` (in a bundle or abbreviated too),
/// `filter-branch`, or a `GIT_*` variable that names a program (any variable but locale and display ones).
/// `--receive-pack` only goes with a push (R-GIT-01), and `--config-env` is R-GIT-02's for every agent. Each in sh,
/// PowerShell and cmd.
#[test]
fn read_only_roles_refuse_git_options_that_run_commands() {
    let denied: [(&str, [&str; 3], &str); 11] = [
        (
            "-c core.pager or core.sshCommand",
            [
                "git -c core.pager='sh -c x' log",
                "git -ccore.sshCommand=build/G1-S2/x.cmd status",
                "cmd /c git -c core.pager=x log",
            ],
            "R-REV-01",
        ),
        (
            "-c of a textconv, diff.external or an alias",
            [
                "git -c diff.x.textconv=build/G1-S2/x log -p",
                "git -c diff.external=build/G1-S2/x.cmd diff",
                "git -c alias.l='!cat src/lib.rs' l",
            ],
            "R-REV-01",
        ),
        (
            "--upload-pack",
            [
                "git fetch --upload-pack=build/G1-S2/x origin",
                "git ls-remote --upload-pack build/G1-S2/x.cmd origin",
                "git log --upload-pack=x",
            ],
            "R-REV-01",
        ),
        (
            "--receive-pack",
            [
                "git send-pack --receive-pack=build/G1-S2/x origin main",
                "git push --receive-pack=x origin",
                "cmd /c git push --receive-pack=x origin",
            ],
            "R-GIT-01",
        ),
        (
            "an ext:: URL",
            [
                "git clone 'ext::sh -c x' build/G1-S2/r",
                "git ls-remote 'ext::cmd /c x'",
                "cmd /c git fetch ext::x",
            ],
            "R-REV-01",
        ),
        (
            "difftool -x or --extcmd",
            [
                "git difftool -x build/G1-S2/x HEAD~1",
                "git difftool --extcmd=build/G1-S2/x.cmd",
                "cmd /c git difftool -y -x x",
            ],
            "R-REV-01",
        ),
        (
            "grep -O, bundled or abbreviated",
            ["git grep -O foo", "git grep -nOvim foo", "git grep --op=x foo"],
            "R-REV-01",
        ),
        (
            "grep --open-files-in-pager",
            [
                "git grep --open-files-in-pager=build/G1-S2/x foo",
                "git grep -iO foo src",
                "cmd /c git grep -O foo",
            ],
            "R-REV-01",
        ),
        (
            "filter-branch",
            [
                "git filter-branch --tree-filter 'rm x' HEAD",
                "git filter-branch --index-filter x HEAD",
                "cmd /c git filter-branch --msg-filter x HEAD",
            ],
            "R-REV-01",
        ),
        (
            "a GIT_ variable that names a program",
            [
                "GIT_PAGER=build/G1-S2/x git log",
                "$env:GIT_EXTERNAL_DIFF = 'build/G1-S2/x.cmd'; git diff",
                r#"cmd /c "set GIT_SSH_COMMAND=x& git log""#,
            ],
            "R-REV-01",
        ),
        (
            "--config-env",
            [
                "LANG='sh -c x' git --config-env=core.pager=LANG log",
                "git --config-env core.pager=LANG log",
                "cmd /c git --config-env=core.pager=LANG log",
            ],
            "R-GIT-02",
        ),
    ];
    let more: [&str; 6] = [
        "env GIT_EDITOR=x git log",
        "export GIT_ASKPASS=build/G1-S2/x; git log -1",
        "GIT_SSH=x git status",
        "git -c core.fsmonitor=build/G1-S2/x status",
        r#"cmd /c "set /p GIT_EXTERNAL_DIFF=<build\G1-S2\r& git diff""#,
        r#"cmd /c "set /a GIT_PAGER=1& git log""#,
    ];
    let allowed: [(&str, Shell); 6] = [
        ("git log --oneline -3 && git diff --stat", Shell::Sh),
        ("git grep -n TODO src", Shell::Sh),
        ("git grep -eOops src", Shell::Sh),
        ("git -c color.ui=never log -1", Shell::Sh),
        ("LANG=C git show HEAD --stat", Shell::Sh),
        ("git grep -n -e TODO -- src", Shell::PowerShell),
    ];
    let mut failures = Vec::new();
    for actor in ALLOWLISTED {
        let spec = allowlisted_spec(actor);
        for (name, forms, rule) in &denied {
            for (form, cmd, shell) in [
                ("sh", forms[0], Shell::Sh),
                ("PowerShell", forms[1], Shell::PowerShell),
                ("cmd", forms[2], Shell::PowerShell),
            ] {
                let v = run_from(&spec, cmd, shell, None);
                failures.extend(mismatch(&format!("{actor}, {name}"), form, cmd, Some(rule), &v));
            }
        }
        for cmd in more {
            let v = run_from(&spec, cmd, Shell::Sh, None);
            failures.extend(mismatch(actor, "sh", cmd, REV, &v));
        }
        for (cmd, shell) in allowed {
            let v = run_from(&spec, cmd, shell, None);
            failures.extend(mismatch(actor, &format!("{shell:?}"), cmd, None, &v));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
