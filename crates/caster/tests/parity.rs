//! CLI/MCP parity (architecture §9, §17): for every MCP tool of `caster::registry()`, the same input gives the
//! same `data` through `caster <path> --json` as through `tools/call` of `caster mcp serve`, and the same error
//! code when it fails. The CLI arguments are generated from the JSON input with the op's own clap arguments.
//!
//! The ops that write (`queue_note`, `ask_add`, `review_packet`, `decide`) change the project, so the CLI calls
//! run in one world and the MCP calls in a second world built by the same deterministic steps; both see the same
//! sequence of calls. Paths, timestamps and SHAs are redacted before the comparison. Every `structuredContent` is
//! also validated against the tool's `outputSchema` from `tools/list`.

mod common;

use caster::registry;
use caster_op::OpEntry;
use caster_op::clap::{ArgAction, Command};
use caster_testkit::FixtureRepo;
use common::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Every family, admin included, so every MCP tool is served.
const FAMILIES: &str = "core,review,owner,economy,recovery,admin";

/// The calls, in order: `(tool, arguments)`. Each MCP tool appears at least once
/// (`parity_samples_cover_every_mcp_tool`); the last calls are error paths.
fn calls() -> Vec<(&'static str, Value)> {
    vec![
        ("status", json!({})),
        ("status", json!({"full": true})),
        ("next", json!({"limit": 3})),
        ("slices", json!({})),
        ("slices", json!({"track": "G1"})),
        (
            "slice",
            json!({"id": "G1-S1", "include": ["evidence", "review", "brief"]}),
        ),
        ("brief_lint", json!({"all": true})),
        ("brief_lint", json!({"id": "G1-S2"})),
        ("lane_plan", json!({"id": "G1-S2"})),
        ("lane_report", json!({"id": "G1-S1"})),
        ("gate_last", json!({})),
        ("queue_note", json!({"text": "the parity run wrote this note"})),
        ("review_packet", json!({"id": "G1-S1"})),
        ("review_digest", json!({"id": "G1-S1", "digest": true})),
        (
            "decide",
            json!({"id": "G1-S1", "n": 1, "decision": "no_change", "reason": "the parity run decided it"}),
        ),
        ("questions", json!({})),
        (
            "ask_add",
            json!({"title": "Retry policy", "question": "How many retries?", "options": ["a=three", "b=five"],
                   "default": "a", "blocks": ["G1-S2"]}),
        ),
        ("questions", json!({"open": true})),
        ("owner_state", json!({})),
        ("budget", json!({})),
        ("quota", json!({})),
        ("cost", json!({"targets": [transcript()], "by": "category"})),
        ("recover", json!({})),
        ("doctor", json!({})),
        ("runs", json!({})),
        ("merge_plan", json!({"ids": ["G1-S1"]})),
        // Error paths.
        ("slice", json!({"id": "G9-S9"})),
        ("lane_report", json!({"id": "G1-S2"})),
        ("review_digest", json!({"id": "G1-S2"})),
        ("lane_plan", json!({"id": "G1-S9"})),
        ("cost", json!({"targets": ["G1-S1"]})),
    ]
}

/// A Claude Code transcript fixture, for `cost`.
fn transcript() -> String {
    fwd(&repo_root().join("fixtures/transcripts/lane.jsonl"))
}

fn mcp_entry(tool: &str) -> OpEntry {
    registry()
        .iter()
        .copied()
        .find(|e| e.mcp.is_some_and(|m| m.tool == tool))
        .unwrap_or_else(|| panic!("no MCP tool {tool}"))
}

/// The CLI arguments of `input` for `entry`: its CLI path, the positionals in index order, then the flags.
fn cli_args(entry: &OpEntry, input: &Value) -> Vec<String> {
    let cmd: Command = (entry.augment)(Command::new(entry.name));
    let mut positionals: Vec<(usize, Vec<String>)> = Vec::new();
    let mut flags: Vec<String> = Vec::new();
    for (key, value) in input.as_object().cloned().unwrap_or_default() {
        let arg = cmd
            .get_arguments()
            .find(|a| a.get_id().as_str() == key)
            .unwrap_or_else(|| panic!("{}: no argument for input field {key}", entry.name));
        let scalars: Vec<Value> = match &value {
            Value::Array(items) => items.clone(),
            other => vec![other.clone()],
        };
        let possible = arg.get_possible_values();
        let values: Vec<String> = scalars
            .iter()
            .map(|v| {
                let text = match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                // A JSON enum value (`no_change`) is the clap value of the same name in kebab case.
                possible
                    .iter()
                    .map(|p| p.get_name().to_string())
                    .find(|p| p.replace('-', "_") == text.replace('-', "_"))
                    .unwrap_or(text)
            })
            .collect();
        if arg.is_positional() {
            positionals.push((arg.get_index().unwrap_or(usize::MAX), values));
            continue;
        }
        let long = format!("--{}", arg.get_long().expect("a flag has a long name"));
        if matches!(arg.get_action(), ArgAction::SetTrue) {
            if value == Value::Bool(true) {
                flags.push(long);
            }
            continue;
        }
        if let Some(delim) = arg.get_value_delimiter() {
            flags.push(long);
            flags.push(values.join(&delim.to_string()));
            continue;
        }
        for v in values {
            flags.push(long.clone());
            flags.push(v);
        }
    }
    positionals.sort_by_key(|(i, _)| *i);
    let mut out: Vec<String> = entry.cli.iter().map(|s| (*s).to_string()).collect();
    out.extend(positionals.into_iter().flat_map(|(_, v)| v));
    out.extend(flags);
    out
}

/// A world with a plan, two committed briefs, a lane with one commit, its recorded report and a recorded review.
/// The same steps give the same SHAs, so two calls give two equal worlds.
fn parity_world() -> World {
    let cfg = format!(
        "schema = 1\n\n[project]\nid = \"{PROJECT}\"\n\n[git]\nrequire_private = false\n\n[gate]\nverify = \"{VERIFY}\"\n\n\
         [[owner_gates]]\nname = \"milestone-1\"\ncovers = [\"G1-*\"]\n"
    );
    let repo = FixtureRepo::new("main");
    repo.write("README.md", "# demo\n");
    repo.git(&["add", "--", "README.md"]);
    let repo = repo
        .commit("Add the README", &[])
        .config(&cfg)
        .plan("G1", &["G1-S1", "G1-S2"])
        .brief("G1-S1")
        .brief("G1-S2")
        .lane("G1-S1", &[("src/g1-s1.txt", "one\n")])
        .push();
    let lane = repo.lane_head("G1-S1").unwrap().to_string();
    let w = World::new(repo);
    let report = format!(
        "Slice: G1-S1\nCommit: {}\nAccepted: yes\nChanged: src/g1-s1.txt (+1 -0)\nNumbers: 1 check\n\
         Deviations: none\nOpen: none\nGate: passed full 0m01s\n",
        &lane[..7]
    );
    let file = w.scratch().join("report.txt");
    std::fs::write(&file, report).unwrap();
    w.ok(&["lane", "report", "G1-S1", "--file", &fwd(&file)]);
    let review = json!({
        "id": "G1-S1", "sha": lane, "reviewer": "sonnet",
        "lenses": [{"name": "correctness", "score": 8}],
        "verdict": "merge_with_fixes", "confirmed": "The file exists.",
        "findings": [{"n": 1, "severity": "NICE", "lens": "tests", "file": "src/g1-s1.txt", "line": 1,
                      "summary": "No test reads it.", "evidence": "none", "failure_scenario": "none",
                      "fix": "add one", "decision": null}],
        "also": []
    });
    let file = w.scratch().join("review.md");
    std::fs::write(&file, format!("```json\n{review}\n```\n")).unwrap();
    w.ok(&["review", "record", "G1-S1", "--file", &fwd(&file)]);
    w
}

/// One call's outcome, normalised: `Ok(data)` or `Err(error code)`, as redacted text.
type Outcome = Result<String, String>;

fn normalise(w: &World, v: &Value) -> String {
    // A queue note's line starts with its wall-clock minute, which the two worlds may straddle.
    static MINUTE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let minute = MINUTE.get_or_init(|| regex::Regex::new(r#""line":"- \d{2}:\d{2} "#).expect("a valid regex"));
    let text = redact_volatile(&w.redact_paths(&v.to_string()));
    minute.replace_all(&text, r#""line":"- [hh:mm] "#).into_owned()
}

/// The CLI outcome of each call, in world `w`.
fn via_cli(w: &World) -> Vec<Outcome> {
    calls()
        .iter()
        .map(|(tool, input)| {
            let entry = mcp_entry(tool);
            let args = cli_args(&entry, input);
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let (env, code) = w.envelope_in(w.root(), &refs, &[]);
            if env["ok"] == true {
                assert!(code == 0 || code == 10, "caster {}: exit {code}", args.join(" "));
                Ok(normalise(w, &env["data"]))
            } else {
                let code_name = env["error"]["code"].as_str().unwrap_or_default().to_string();
                assert_ne!(
                    code_name,
                    "USAGE",
                    "caster {} is not a valid command line: {env:#}",
                    args.join(" ")
                );
                Err(code_name)
            }
        })
        .collect()
}

/// The MCP session of world `w`: `initialize`, `tools/list`, then every call; returns the listing and the
/// outcome of each call.
fn via_mcp(w: &World) -> (Value, Vec<(Outcome, Option<Value>)>) {
    let mut lines = vec![
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
               "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "parity", "version": "0"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    ];
    for (i, (tool, input)) in calls().iter().enumerate() {
        lines.push(json!({"jsonrpc": "2.0", "id": 100 + i, "method": "tools/call",
                          "params": {"name": tool, "arguments": input}}));
    }
    let stdin: String = lines.iter().map(|l| format!("{l}\n")).collect();
    let mut cmd = w.cmd(w.root());
    cmd.args(["mcp", "serve", "--families", FAMILIES]).write_stdin(stdin);
    let out = cmd.output().expect("caster mcp serve spawns");
    assert!(
        out.status.success(),
        "mcp serve: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut by_id: BTreeMap<i64, Value> = BTreeMap::new();
    for line in String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let v: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"));
        let id = v["id"].as_i64().expect("every response has an id");
        by_id.insert(id, v);
    }
    let listing = by_id[&1]["result"].clone();
    let outcomes = (0..calls().len())
        .map(|i| {
            let r = &by_id[&(100 + i as i64)];
            let result = &r["result"];
            assert!(r.get("error").is_none(), "call {i} is a JSON-RPC error: {r:#}");
            let text = result["content"][0]["text"].as_str().unwrap_or_default();
            if result["isError"] == true {
                let body: Value = serde_json::from_str(text).unwrap();
                (
                    Err(body["error"]["code"].as_str().unwrap_or_default().to_string()),
                    None,
                )
            } else {
                let data: Value = serde_json::from_str(text).unwrap();
                if let Some(sc) = result.get("structuredContent") {
                    assert_eq!(sc, &data, "structuredContent is the text block's JSON");
                }
                (Ok(normalise(w, &data)), result.get("structuredContent").cloned())
            }
        })
        .collect();
    (listing, outcomes)
}

#[test]
fn parity_samples_cover_every_mcp_tool() {
    let sampled: BTreeSet<&str> = calls().iter().map(|(t, _)| *t).collect();
    let tools: BTreeSet<&str> = registry().iter().filter_map(|e| e.mcp.map(|m| m.tool)).collect();
    assert_eq!(
        sampled, tools,
        "every MCP tool needs a parity sample, and only MCP tools have one"
    );
}

#[test]
fn parity_cli_args_follow_the_clap_arguments() {
    let decide = mcp_entry("decide");
    let args = cli_args(
        &decide,
        &json!({"id": "G1-S1", "n": 2, "decision": "no_change", "reason": "r"}),
    );
    assert_eq!(args, ["review", "decide", "G1-S1", "2", "no-change", "--reason", "r"]);
    let status = mcp_entry("status");
    assert_eq!(
        cli_args(&status, &json!({"full": true, "card": false})),
        ["status", "--full"]
    );
}

#[test]
fn parity_cli_and_mcp_give_the_same_data() {
    let a = parity_world();
    let b = parity_world();
    assert_eq!(a.repo.head(), b.repo.head(), "the two worlds are equal");
    let cli = via_cli(&a);
    let (listing, mcp) = via_mcp(&b);

    let schemas: BTreeMap<String, Value> = listing["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["name"].as_str().unwrap().to_string(), t["outputSchema"].clone()))
        .collect();
    let tools: BTreeSet<&str> = registry().iter().filter_map(|e| e.mcp.map(|m| m.tool)).collect();
    assert_eq!(
        schemas.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        tools,
        "tools/list serves every MCP tool with --families {FAMILIES}"
    );

    for (i, ((tool, input), (c, (m, structured)))) in calls().iter().zip(cli.iter().zip(mcp.iter())).enumerate() {
        assert_eq!(c, m, "call {i}: {tool} {input} differs between the CLI and MCP");
        if let Some(sc) = structured {
            let validator = jsonschema::validator_for(&schemas[*tool]).expect("the output schema compiles");
            let problems: Vec<String> = validator.iter_errors(sc).map(|e| e.to_string()).collect();
            assert!(
                problems.is_empty(),
                "call {i}: {tool} breaks its outputSchema: {problems:?}"
            );
        }
    }
    let failed: Vec<(usize, &str)> = cli
        .iter()
        .enumerate()
        .filter_map(|(i, c)| c.as_ref().err().map(|code| (i, code.as_str())))
        .collect();
    assert_eq!(
        failed,
        [
            (26, "NOT_FOUND"),
            (27, "NOT_FOUND"),
            (28, "NOT_FOUND"),
            (29, "BRIEF_UNCOMMITTED"),
            (30, "NOT_FOUND")
        ],
        "the error paths fail with their codes, and nothing else does: {cli:#?}"
    );
}
