//! `--json` works on every command, with no exceptions (architecture §6.1, §8.1): for every op of
//! `caster::registry()`, the built binary prints exactly one envelope on stdout for `--help`, for a usage error,
//! and for a real run, and its exit code is the one the envelope implies (§6.2).
//!
//! The real run gives each op its required arguments and, when its effect is not Read, `--plan`, so nothing is
//! written; owner acts are refused before their body (no terminal here). Whatever the op answers, the envelope
//! names the op and its data contract.

mod common;

use caster::registry;
use caster_contracts::ErrorCode;
use caster_op::clap::{ArgAction, Command};
use caster_op::{Effect, OpEntry};
use caster_testkit::FixtureRepo;
use common::*;
use serde_json::Value;

fn entries() -> Vec<OpEntry> {
    registry().iter().copied().collect()
}

/// The exit code an envelope implies: 0 for ok (10 when the data reports findings), else its error's.
fn implied_exit(env: &Value) -> Vec<i32> {
    if env["ok"] == true {
        return if env["data"]["ok"] == false { vec![10] } else { vec![0] };
    }
    let code = env["error"]["code"].as_str().unwrap_or_default();
    let e = ErrorCode::ALL
        .iter()
        .find(|c| c.as_str() == code)
        .unwrap_or_else(|| panic!("unknown error code {code}"));
    vec![i32::from(e.exit_code())]
}

/// A world with a config, a committed brief and a lane, for the run path.
fn world() -> World {
    let cfg = format!(
        "schema = 1\n\n[project]\nid = \"{PROJECT}\"\n\n[git]\nrequire_private = false\n\n[gate]\nverify = \"{VERIFY}\"\n"
    );
    let repo = FixtureRepo::new("main");
    repo.write("README.md", "# demo\n");
    repo.git(&["add", "--", "README.md"]);
    let repo = repo
        .commit("Add the README", &[])
        .config(&cfg)
        .brief("G1-S1")
        .lane("G1-S1", &[("src/g1-s1.txt", "one\n")])
        .push();
    let w = World::new(repo);
    let lane = fwd(&w.scratch().join("lane"));
    let branch = caster_testkit::lane_branch("G1-S1");
    w.git_in(w.root(), &["worktree", "add", "-q", &lane, &branch]);
    let head = w.repo.lane_head("G1-S1").unwrap()[..7].to_string();
    let report =
        format!("Slice: G1-S1\nCommit: {head}\nAccepted: yes\nChanged: src/g1-s1.txt\nGate: passed full 0m01s\n");
    std::fs::write(w.scratch().join("report.txt"), report).unwrap();
    let review = serde_json::json!({
        "id": "G1-S1", "sha": head, "reviewer": "sonnet", "verdict": "merge",
        "lenses": [], "findings": [], "also": []
    });
    std::fs::write(w.scratch().join("review.md"), format!("```json\n{review}\n```\n")).unwrap();
    w
}

/// The value of a required argument: the first possible value, else one chosen by the argument's name.
fn value_for(entry: &OpEntry, id: &str, w: &World) -> String {
    let scratch = fwd(w.scratch());
    match (entry.name, id) {
        ("config.get" | "config.explain", _) => "gate.verify".into(),
        ("schema.show", _) => "caster.status/1".into(),
        ("schema.dump", _) => format!("{scratch}/schemas"),
        ("measure.forks", _) | ("measure.context", _) => format!("{scratch}/none.jsonl"),
        ("signoff", _) => "milestone-1".into(),
        ("evidence.file", "sha") => "0123abcd".into(),
        (_, "n") => "1".into(),
        (_, "name") => "kimi".into(),
        (_, "summary" | "text" | "reason") => "a summary".into(),
        (_, "targets") => "G1-S1".into(),
        _ => "G1-S1".into(),
    }
}

/// The command line of a real run of `entry`: its path, every required argument, `--plan` unless it only reads,
/// and `--timeout 1` for `gate wait` (which would otherwise wait up to nine minutes).
fn run_line(entry: &OpEntry, w: &World) -> Vec<String> {
    let cmd: Command = (entry.augment)(Command::new(entry.name));
    let mut line: Vec<String> = entry.cli.iter().map(|s| (*s).to_string()).collect();
    let mut positionals: Vec<(usize, String)> = Vec::new();
    for arg in cmd.get_arguments().filter(|a| a.is_required_set()) {
        let id = arg.get_id().as_str();
        let value = arg
            .get_possible_values()
            .first()
            .map(|p| p.get_name().to_string())
            .unwrap_or_else(|| value_for(entry, id, w));
        if arg.is_positional() {
            positionals.push((arg.get_index().unwrap_or(usize::MAX), value));
        } else if !matches!(arg.get_action(), ArgAction::SetTrue) {
            let flag = match arg.get_long() {
                Some(l) => format!("--{l}"),
                None => format!("-{}", arg.get_short().expect("a flag has a name")),
            };
            line.push(flag);
            line.push(value);
        }
    }
    positionals.sort_by_key(|(i, _)| *i);
    let at = entry.cli.len();
    for (n, (_, v)) in positionals.into_iter().enumerate() {
        line.insert(at + n, v);
    }
    // Arguments an op needs although clap cannot require them: one of two forms, or a source to read.
    let scratch = w.scratch();
    let extra: Vec<String> = match entry.name {
        "rollback" => vec!["20260101-000000-000000".into()],
        "decision.add" => vec!["--from-question".into(), "1".into()],
        "brief.lint" | "review.check" => vec!["G1-S1".into()],
        "lane.setup" => vec![fwd(&scratch.join("lane"))],
        "lane.report" => vec!["--file".into(), fwd(&scratch.join("report.txt"))],
        "review.record" => vec!["--file".into(), fwd(&scratch.join("review.md"))],
        "lane.clean" => vec!["--merged".into()],
        "workflow.render" => vec!["--ids".into(), "G1-S1".into()],
        "run" => vec!["--executor".into(), "kimi".into()],
        "baseline.accept" => vec!["G1-S1".into(), "0123abcd".into()],
        _ => Vec::new(),
    };
    line.extend(extra);
    if entry.effect != Effect::Read {
        line.push("--plan".into());
    }
    if entry.name == "gate.wait" {
        line.extend(["--timeout".into(), "1".into()]);
    }
    line
}

#[test]
fn json_help_is_one_envelope_for_every_op() {
    let w = World::new(FixtureRepo::new("main"));
    for e in entries() {
        let mut args: Vec<&str> = e.cli.to_vec();
        args.extend(["--help", "--json"]);
        let run = w.run_in(w.scratch(), &args, &[]);
        let env = run.json();
        assert_eq!(run.code, 0, "caster {} --help --json: {env:#}", e.command_line());
        assert_eq!(env["ok"], true, "{env:#}");
        assert_eq!(env["data_contract"], "caster.help/1", "{env:#}");
        assert_eq!(env["op"], e.name, "{env:#}");
        let text = env["data"]["text"].as_str().unwrap_or_default();
        assert!(text.contains("Usage: caster"), "{}: {text}", e.name);
    }
}

#[test]
fn json_usage_error_is_one_envelope_for_every_op() {
    let w = World::new(FixtureRepo::new("main"));
    for e in entries() {
        let mut args: Vec<&str> = e.cli.to_vec();
        args.extend(["--no-such-flag", "--json"]);
        let run = w.run_in(w.scratch(), &args, &[]);
        let env = run.json();
        assert_eq!(
            run.code,
            2,
            "caster {} --no-such-flag --json: {env:#}",
            e.command_line()
        );
        assert_eq!(env["ok"], false);
        assert_eq!(env["error"]["code"], "USAGE", "{env:#}");
        assert_eq!(env["op"], e.name, "{env:#}");
        assert!(
            run.stderr.trim().is_empty(),
            "--json writes nothing on stderr: {}",
            run.stderr
        );
    }
}

#[test]
fn json_run_is_one_envelope_for_every_op() {
    let w = world();
    let mut refused_before_body = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    for e in entries() {
        let line = run_line(&e, &w);
        let mut args: Vec<&str> = line.iter().map(String::as_str).collect();
        args.push("--json");
        let run = w.run_in(w.root(), &args, &[]);
        let env = run.json();
        let shown = line.join(" ");
        assert_eq!(env["contract"], "caster/1", "caster {shown}: {env:#}");
        assert_eq!(env["op"], e.name, "caster {shown}: {env:#}");
        // `status` serves its card, with the card's own contract, unless asked for `--full`.
        let contract = if e.name == "status" && !line.iter().any(|a| a == "--full") {
            "caster.status.card/1"
        } else {
            e.data_contract
        };
        assert_eq!(env["data_contract"], contract, "caster {shown}: {env:#}");
        assert!(
            implied_exit(&env).contains(&run.code),
            "caster {shown}: exit {} for {env:#}",
            run.code
        );
        assert!(
            env["meta"]["version"].is_string() && env["meta"]["elapsed_ms"].is_u64(),
            "caster {shown}: {env:#}"
        );
        // The payload matches the committed schema of its contract (the error, its error schema).
        let (schema_name, payload) = if env["ok"] == true {
            (contract.to_string(), &env["data"])
        } else {
            ("caster.error/1".to_string(), &env["error"])
        };
        let schema =
            caster_contracts::schema::schema(&schema_name).unwrap_or_else(|| panic!("no schema {schema_name}"));
        let validator = jsonschema::validator_for(schema.as_value()).expect("the schema compiles");
        let errors: Vec<String> = validator.iter_errors(payload).map(|x| x.to_string()).collect();
        if !errors.is_empty() {
            problems.push(format!(
                "caster {shown}: the payload does not match {schema_name}: {errors:?}"
            ));
        }
        if env["ok"] == false {
            let code = env["error"]["code"].as_str().unwrap_or_default();
            match code {
                "USAGE" => problems.push(format!("caster {shown} is not a valid command line: {}", env["error"])),
                "INTERNAL" => problems.push(format!("caster {shown} stopped on an internal error: {}", env["error"])),
                "OWNER_ONLY" => refused_before_body.push(e.name),
                _ => {}
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
    assert_eq!(
        refused_before_body,
        [
            "specialist.hire",
            "ask.answer",
            "ask.release",
            "hold",
            "go",
            "signoff",
            "allow-protected",
            "attest-private",
            "request",
            "cancel",
            "charter.open",
            "baseline.accept",
            "machine",
            "engine.start",
            "engine.stop"
        ],
        "owner acts are refused without a terminal, and only they"
    );
    assert_eq!(
        w.git_in(w.root(), &["status", "--porcelain"]),
        "",
        "--plan and the read-only ops wrote nothing into the repository"
    );
}

/// The commands the binary dispatches before the CLI adapter (`mcp`, `mcp serve`) also answer
/// `--help --json` with one envelope, as every command does; `cargo xtask reference` walks their `--help` too.
#[test]
fn json_help_is_one_envelope_for_binary_dispatched_commands() {
    let w = World::new(FixtureRepo::new("main"));
    for path in [&["mcp"][..], &["mcp", "serve"]] {
        let mut args: Vec<&str> = path.to_vec();
        args.extend(["--help", "--json"]);
        let run = w.run_in(w.scratch(), &args, &[]);
        let env =
            one_json(&run.stdout).unwrap_or_else(|e| panic!("caster {} --help --json: {e}: {run:?}", path.join(" ")));
        assert_eq!(
            (run.code, env["data_contract"].clone()),
            (0, "caster.help/1".into()),
            "{env:#}"
        );
    }
}

#[test]
fn error_messages_never_echo_a_secret_argument() {
    let w = world();
    // Assembled at run time: a token typed where a slice ID belongs.
    let token = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
    for args in [
        vec!["slice", "new", token.as_str(), "--json"],
        vec!["review", "show", token.as_str(), "--json"],
    ] {
        let run = w.run_in(w.root(), &args, &[]);
        let env = run.json();
        assert_eq!(env["ok"], false, "{env}");
        let message = env["error"]["message"].as_str().unwrap_or_default();
        assert!(!message.contains(&token), "{message}");
        assert!(message.contains("[redacted: github token]"), "{message}");
    }
}
