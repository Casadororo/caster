//! The built `caster-guard` end to end (architecture §7.6, §12.2 item 4, R-EXEC-01): every case of the guard
//! policy fixture through the binary, its neutral stderr, and the ways it fails closed.
//!
//! The fixture's `{root}` placeholder becomes a real temporary directory, so the binary canonicalises real
//! paths: `{root}/exec/clone` is the clone, `{root}/exec/home/caster` holds the policy, and `{root}/tmp` and
//! `{root}/exec/home/caster/bin` are readable.

use caster_contracts::LEAK_TERMS;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const BLOCKED: &str = "Blocked: not permitted in this sandbox.";

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_caster-guard")
}

fn repo_file(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel)
}

/// A sandbox on disk, laid out as the guard fixture expects.
struct World {
    _dir: tempfile::TempDir,
    /// The temporary root with forward slashes (`C:/...` on Windows).
    root: String,
    /// The same root as Git Bash writes it (`/c/...` on Windows).
    posix: String,
    clone: PathBuf,
    policy: PathBuf,
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().expect("tempdir");
        let canonical = std::fs::canonicalize(dir.path()).expect("canonical temp dir");
        let text = canonical.to_string_lossy().into_owned();
        let root = text.strip_prefix(r"\\?\").unwrap_or(&text).replace('\\', "/");
        let posix = if cfg!(windows) {
            format!("/{}{}", root[..1].to_lowercase(), &root[2..])
        } else {
            root.clone()
        };
        let clone = PathBuf::from(format!("{root}/exec/clone"));
        for d in ["exec/clone/src", "exec/home/caster/bin", "tmp"] {
            std::fs::create_dir_all(format!("{root}/{d}")).expect("dir");
        }
        let policy = PathBuf::from(format!("{root}/exec/home/caster/guard-policy.json"));
        let w = World {
            _dir: dir,
            root,
            posix,
            clone,
            policy,
        };
        let spec = serde_json::to_value(w.fixture()["guard"].clone()).expect("json");
        w.write_policy(&spec);
        w
    }

    fn subst(&self, s: &str) -> String {
        s.replace("{home}", &format!("{}/home", self.root))
            .replace("{root}", &self.root)
            .replace("{posix}", &self.posix)
    }

    /// `fixtures/policy/guard.toml` with the placeholders substituted.
    fn fixture(&self) -> toml::Table {
        let path = repo_file("fixtures/policy/guard.toml");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        toml::from_str(&self.subst(&text)).expect("guard.toml")
    }

    fn write_policy(&self, spec: &Value) {
        std::fs::write(&self.policy, spec.to_string()).expect("policy");
    }

    fn policy_arg(&self) -> String {
        self.policy.to_string_lossy().into_owned()
    }
}

/// Runs the guard with `args` in `cwd`, feeding `stdin`.
fn guard(args: &[&str], stdin: &[u8], cwd: &Path) -> Output {
    let mut child = Command::new(bin())
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn caster-guard");
    {
        let mut pipe = child.stdin.take().expect("stdin");
        // The guard may block before reading everything; a closed pipe is no failure here.
        let _ = pipe.write_all(stdin);
    }
    child.wait_with_output().expect("wait")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("utf-8 output")
}

/// The rule IDs of `methodology/rules.toml`, lowercased.
fn rule_ids() -> Vec<String> {
    let path = repo_file("methodology/rules.toml");
    let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let table: toml::Table = toml::from_str(&raw).expect("rules.toml");
    let ids: Vec<String> = table["rule"]
        .as_array()
        .expect("[[rule]]")
        .iter()
        .filter_map(|r| r.get("id").and_then(toml::Value::as_str))
        .map(|id| id.trim_end_matches('*').to_lowercase())
        .collect();
    assert!(ids.len() > 10, "rules.toml lists the rules");
    ids
}

/// Text the executor may see: no rule ID, no leak term, no guard-scan term, no tool name, no path of the
/// sandbox.
fn assert_neutral(what: &str, out: &str, w: &World, ids: &[String]) {
    let lower = out.to_lowercase();
    let id_shape = Regex::new(r"\br-[a-z]+-").expect("regex");
    assert!(!id_shape.is_match(&lower), "{what}: a rule ID in {out:?}");
    for id in ids {
        assert!(!lower.contains(id.as_str()), "{what}: rule {id} in {out:?}");
    }
    for term in LEAK_TERMS.iter().chain(&["projects/", "credentials", "caster"]) {
        assert!(!lower.contains(&term.to_lowercase()), "{what}: `{term}` in {out:?}");
    }
    for path in [&w.root, &w.posix] {
        assert!(
            !lower.contains(&path.to_lowercase()),
            "{what}: a sandbox path in {out:?}"
        );
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    argv: Option<Vec<String>>,
    tool: Option<String>,
    input: Option<toml::Value>,
    cwd: Option<String>,
    os: Option<String>,
    expect: String,
    kind: Option<String>,
    #[allow(dead_code)]
    note: Option<String>,
}

fn runs_here(os: Option<&str>) -> bool {
    match os {
        Some("windows") => cfg!(windows),
        Some("unix") => !cfg!(windows),
        _ => true,
    }
}

/// One fixture case through `check` and `explain`: (check's output, explain's output).
fn run_case(w: &World, case: &Case) -> (Output, Output) {
    let policy = w.policy_arg();
    let cwd = case.cwd.as_ref().map_or_else(|| w.clone.clone(), PathBuf::from);
    match (&case.argv, &case.tool) {
        (Some(argv), None) => {
            let run = |sub: &str| {
                let mut args = vec![sub, "--policy", &policy, "--format", "argv", "--"];
                args.extend(argv.iter().map(String::as_str));
                guard(&args, b"", &cwd)
            };
            (run("check"), run("explain"))
        }
        (None, Some(tool)) => {
            let input = serde_json::to_value(case.input.clone().unwrap_or(toml::Value::Table(Default::default())))
                .expect("json");
            let call = json!({
                "session_id": "s-1",
                "hook_event_name": "PreToolUse",
                "tool_name": tool,
                "tool_input": input,
                "cwd": cwd,
            })
            .to_string();
            let run = |sub: &str| {
                guard(
                    &[sub, "--policy", &policy, "--format", "toolcall"],
                    call.as_bytes(),
                    &cwd,
                )
            };
            (run("check"), run("explain"))
        }
        _ => panic!("give exactly one of argv and tool: {case:?}"),
    }
}

/// For every deny case of the guard policy fixture, the binary blocks with the fixed neutral line and a
/// neutral hint: its stderr holds no rule ID and no term of `LEAK_TERMS`. Every allow case passes silently, and
/// `explain` reports the fixture's kind.
#[test]
fn guard_reasons_are_neutral() {
    let w = World::new();
    let ids = rule_ids();
    let cases: Vec<Case> = w.fixture()["case"].clone().try_into().expect("cases");
    let (mut denies, mut allows) = (0, 0);
    let mut failures = Vec::new();
    for (n, case) in cases.iter().enumerate() {
        if !runs_here(case.os.as_deref()) {
            continue;
        }
        let (check, explain) = run_case(&w, case);
        let (err, out) = (text(&check.stderr), text(&check.stdout));
        let explained = text(&explain.stdout);
        match case.expect.as_str() {
            "deny" => {
                denies += 1;
                assert_neutral(&format!("case {n} stderr"), &err, &w, &ids);
                assert_neutral(&format!("case {n} explain"), &explained, &w, &ids);
                let lines: Vec<&str> = err.lines().collect();
                let ok = check.status.code() == Some(2)
                    && out.is_empty()
                    && lines.first() == Some(&BLOCKED)
                    && lines.len() == 2
                    && lines[1].starts_with("Hint: ")
                    && explain.status.code() == Some(2)
                    && explained.starts_with("verdict: deny\n")
                    && case
                        .kind
                        .as_deref()
                        .is_none_or(|k| explained.contains(&format!("\nkind: {k}\n")));
                if !ok {
                    failures.push(format!(
                        "  case {n} {case:?}: check {:?} {err:?} {out:?}; explain {:?} {explained:?}",
                        check.status.code(),
                        explain.status.code()
                    ));
                }
            }
            "allow" => {
                allows += 1;
                let ok = check.status.code() == Some(0)
                    && out.is_empty()
                    && err.is_empty()
                    && explain.status.code() == Some(0)
                    && explained == "verdict: allow\n";
                if !ok {
                    failures.push(format!(
                        "  case {n} {case:?}: check {:?} {err:?}; explain {:?} {explained:?}",
                        check.status.code(),
                        explain.status.code()
                    ));
                }
            }
            other => panic!("case {n}: unknown expect {other}"),
        }
    }
    assert!(
        failures.is_empty(),
        "guard.toml through the binary:\n{}",
        failures.join("\n")
    );
    assert!(denies >= 10 && allows >= 5, "{denies} denies, {allows} allows");
}

/// A call that itself names the primary's terms, rule IDs and sandbox paths is blocked without echoing any of
/// them.
#[test]
fn guard_bin_blocks_without_echoing_the_call() {
    let w = World::new();
    let ids = rule_ids();
    let policy = w.policy_arg();
    let mut calls = Vec::new();
    for term in LEAK_TERMS {
        calls.push(json!({ "tool_name": "shell", "tool_input": { "command": format!("cat /x/{term}/f.json") } }));
        calls.push(json!({ "tool_name": "write_file", "tool_input": { "path": format!("{}/{term}.txt", w.root) } }));
        calls.push(json!({ "tool_name": "shell", "tool_input": { "command": format!("echo '{term}") } }));
    }
    calls.push(json!({ "tool_name": "shell", "tool_input": { "command": "git push origin R-GIT-01" } }));
    calls.push(json!({ "tool_name": "shell", "tool_input": { "command": format!("ls {}/exec/home", w.posix) } }));
    for call in calls {
        let o = guard(&["check", "--policy", &policy], call.to_string().as_bytes(), &w.clone);
        let err = text(&o.stderr);
        assert_eq!(o.status.code(), Some(2), "{call}: {err}");
        assert!(err.starts_with(BLOCKED), "{call}: {err}");
        assert_neutral(&call.to_string(), &err, &w, &ids);
    }
}

/// An unreadable, malformed or invalid policy blocks even a call it would allow, with the bare blocked line.
#[test]
fn guard_bin_fails_closed_without_a_usable_policy() {
    let w = World::new();
    let ids = rule_ids();
    let dir = PathBuf::from(format!("{}/exec/home/caster/bin", w.root));
    let bad = PathBuf::from(format!("{}/exec/home/caster/bad.json", w.root));
    let mut policies: Vec<(PathBuf, Option<&[u8]>)> = vec![
        (PathBuf::from(format!("{}/exec/home/caster/missing.json", w.root)), None),
        (dir, None),
    ];
    for content in [
        &b""[..],
        b"{not json",
        b"[]",
        b"{}",
        b"{\"clone\": 7}",
        b"{\"clone\": \"relative/clone\"}",
    ] {
        policies.push((bad.clone(), Some(content)));
    }
    for (path, content) in policies {
        if let Some(c) = content {
            std::fs::write(&path, c).expect("write policy");
        }
        let p = path.to_string_lossy().into_owned();
        let argv = guard(&["check", "--policy", &p, "--", "git", "status"], b"", &w.clone);
        let call = json!({ "tool_name": "read_file", "tool_input": { "path": "src/lib.rs" } }).to_string();
        let tool = guard(&["check", "--policy", &p], call.as_bytes(), &w.clone);
        for o in [argv, tool] {
            let err = text(&o.stderr);
            assert_eq!(o.status.code(), Some(2), "{p} {content:?}: {err}");
            assert_eq!(err.trim_end(), BLOCKED, "{p} {content:?}");
            assert!(o.stdout.is_empty());
            assert_neutral(&p, &err, &w, &ids);
        }
    }
    // The same call passes with the real policy, so the blocks above come from the policy alone.
    let ok = guard(
        &["check", "--policy", &w.policy_arg(), "--", "git", "status"],
        b"",
        &w.clone,
    );
    assert_eq!(ok.status.code(), Some(0), "{}", text(&ok.stderr));
}

/// A call the guard cannot read blocks.
#[test]
fn guard_bin_fails_closed_on_unreadable_calls() {
    let w = World::new();
    let policy = w.policy_arg();
    let calls: &[&[u8]] = &[
        b"",
        b"\n",
        b"not json",
        b"[\"shell\"]",
        b"{}",
        b"{\"tool_input\": {\"command\": \"ls\"}}",
        b"{\"tool_name\": 3, \"tool_input\": {}}",
        b"{\"tool_name\": \"shell\", \"tool_input\": {\"command\": \"ls\"}",
        b"{\"tool_name\": \"\xff\xfe\", \"tool_input\": {}}",
    ];
    for call in calls {
        let o = guard(&["check", "--policy", &policy, "--format", "toolcall"], call, &w.clone);
        assert_eq!(o.status.code(), Some(2), "{call:?}");
        assert_eq!(text(&o.stderr).trim_end(), BLOCKED, "{call:?}");
        assert!(o.stdout.is_empty(), "{call:?}");
    }
    let empty = guard(&["check", "--policy", &policy, "--format", "argv", "--"], b"", &w.clone);
    assert_eq!(empty.status.code(), Some(2), "an empty argv names no command");
}

/// A malformed command line blocks too, and never prints a term of the primary.
#[test]
fn guard_bin_fails_closed_on_usage_errors() {
    let w = World::new();
    let ids = rule_ids();
    let policy = w.policy_arg();
    let lines: Vec<Vec<&str>> = vec![
        vec![],
        vec!["allow"],
        vec!["check"],
        vec!["check", "--policy"],
        vec!["check", "--policy", &policy, "--format", "json"],
        vec!["check", "--policy", &policy, "--format", "toolcall", "--", "ls"],
        vec!["check", "--policy", &policy, "git", "status"],
        vec!["explain", "--", "ls"],
    ];
    for args in lines {
        let o = guard(&args, b"{}", &w.clone);
        let err = text(&o.stderr);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {err}");
        assert!(o.stdout.is_empty(), "{args:?}");
        assert!(err.starts_with("error: "), "{args:?}: {err}");
        let lower = err.to_lowercase();
        for term in LEAK_TERMS {
            assert!(!lower.contains(term), "{args:?}: `{term}` in {err}");
        }
        assert!(!ids.iter().any(|id| lower.contains(id.as_str())), "{args:?}: {err}");
    }
    let help = guard(&["--help"], b"", &w.clone);
    assert_eq!(help.status.code(), Some(0));
    let out = text(&help.stdout).to_lowercase();
    assert!(
        out.contains("check --policy") && out.contains("explain --policy"),
        "{out}"
    );
    assert!(!LEAK_TERMS.iter().any(|t| out.contains(t)), "{out}");
}

/// Relative paths and bare commands act in the working directory, so a working directory outside the sandbox
/// blocks, from the process, the call's `cwd` or `--cwd`.
#[test]
fn guard_bin_working_directory_must_be_inside() {
    let w = World::new();
    let policy = w.policy_arg();
    let outside = PathBuf::from(&w.root);
    let code = |args: &[&str], stdin: &[u8], cwd: &Path| guard(args, stdin, cwd).status.code();
    let argv = ["check", "--policy", &policy, "--", "cargo", "test"];
    assert_eq!(code(&argv, b"", &w.clone), Some(0));
    assert_eq!(code(&argv, b"", &outside), Some(2));
    let clone = w.clone.to_string_lossy().into_owned();
    let flagged = ["check", "--policy", &policy, "--cwd", &clone, "--", "cargo", "test"];
    assert_eq!(code(&flagged, b"", &outside), Some(0));
    let call = |cwd: &str| json!({ "tool_name": "shell", "tool_input": { "command": "cargo test" }, "cwd": cwd });
    let toolcall = ["check", "--policy", &policy];
    assert_eq!(code(&toolcall, call(&clone).to_string().as_bytes(), &outside), Some(0));
    assert_eq!(code(&toolcall, call(&w.root).to_string().as_bytes(), &w.clone), Some(2));
    let posix_clone = format!("{}/exec/clone", w.posix);
    assert_eq!(
        code(&toolcall, call(&posix_clone).to_string().as_bytes(), &outside),
        Some(0),
        "a Git Bash cwd"
    );
}

/// Makes `link` point at the directory `target`: a symlink on unix, a junction on Windows. `false` when this
/// machine cannot.
fn link_dir(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        let native = |p: &Path| p.to_string_lossy().replace('/', "\\");
        Command::new("cmd")
            .args(["/C", "mklink", "/J", &native(link), &native(target)])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
            && link.exists()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        false
    }
}

/// A link inside the clone that points out of it does not widen the sandbox, and a clone named through a link
/// still matches the paths the checks canonicalise.
#[test]
fn guard_bin_links_resolve_on_disk() {
    let w = World::new();
    let policy = w.policy_arg();
    let elsewhere = PathBuf::from(format!("{}/elsewhere", w.root));
    std::fs::create_dir_all(&elsewhere).expect("elsewhere");
    let escape = w.clone.join("escape");
    if !link_dir(&elsewhere, &escape) {
        eprintln!("skipped: this machine cannot create a directory link");
        return;
    }
    let write = |path: &str| json!({ "tool_name": "write_file", "tool_input": { "path": path, "content": "x" } });
    let check = |policy: &str, call: &Value, cwd: &Path| {
        guard(&["check", "--policy", policy], call.to_string().as_bytes(), cwd)
            .status
            .code()
    };
    assert_eq!(
        check(&policy, &write("escape/x.txt"), &w.clone),
        Some(2),
        "through the link"
    );
    assert_eq!(check(&policy, &write("src/x.txt"), &w.clone), Some(0));

    // The policy names the clone through a link; paths written either way resolve to the same clone.
    let alias = PathBuf::from(format!("{}/alias", w.root));
    assert!(link_dir(&w.clone, &alias), "a second link");
    let mut spec = serde_json::to_value(w.fixture()["guard"].clone()).expect("json");
    spec["clone"] = json!(alias);
    let aliased = PathBuf::from(format!("{}/exec/home/caster/aliased.json", w.root));
    std::fs::write(&aliased, spec.to_string()).expect("policy");
    let aliased = aliased.to_string_lossy().into_owned();
    let real = format!("{}/src/a.rs", w.clone.to_string_lossy());
    let via_alias = format!("{}/src/a.rs", alias.to_string_lossy());
    assert_eq!(check(&aliased, &write(&real), &w.clone), Some(0), "the real path");
    assert_eq!(check(&aliased, &write(&via_alias), &alias), Some(0), "the aliased path");
    assert_eq!(check(&aliased, &write("escape/x.txt"), &alias), Some(2));
    assert_eq!(
        check(
            &aliased,
            &write(&format!("{}/x.txt", elsewhere.to_string_lossy())),
            &w.clone
        ),
        Some(2)
    );
}
