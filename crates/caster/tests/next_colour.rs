//! Through the built binary: `caster next` proposes no brief or launch for a slice whose dependency has not
//! merged, and lists it after the ranked actions with what it waits on (architecture §13); the text output is
//! coloured only when asked for, and never in `--json` or under `NO_COLOR` (architecture §8.1).

mod common;

use caster_testkit::FixtureRepo;
use common::*;
use serde_json::Value;

const DEP: &str = "G1-S1";
const PLANNED: &str = "G1-S2";
const BRIEFED: &str = "G1-S3";

/// G1-S1, G1-S2 (planned, depends on G1-S1) and G1-S3 (briefed, depends on G1-S1); G1-S1 merged when `merged`.
fn world(merged: bool) -> World {
    world_titled(merged, "The base")
}

/// [`world`] with G1-S1 titled `title`, the body of a TOML basic string.
fn world_titled(merged: bool, title: &str) -> World {
    let cfg = format!("schema = 1\n\n[project]\nid = \"{PROJECT}\"\n\n[gate]\nverify = \"{VERIFY}\"\n");
    let repo = FixtureRepo::new("main");
    repo.write("README.md", "# demo\n");
    repo.git(&["add", "--", "README.md"]);
    let repo = repo
        .commit("Add the README", &[])
        .config(&cfg)
        .plan("G1", &[DEP, PLANNED, BRIEFED]);
    let plan = format!(
        "[[slice]]\nid = \"{DEP}\"\ntitle = \"{title}\"\n\n\
         [[slice]]\nid = \"{PLANNED}\"\ntitle = \"Built on the base\"\ndepends = [\"{DEP}\"]\n\n\
         [[slice]]\nid = \"{BRIEFED}\"\ntitle = \"Also on the base\"\ndepends = [\"{DEP}\"]\n"
    );
    let rel = repo.project_config().paths.plan.clone();
    repo.write(&rel, &plan);
    repo.git(&["add", "--", &rel]);
    let repo = repo.commit("Plan G1: the dependencies", &[]).brief(BRIEFED);
    let repo = if merged {
        repo.brief(DEP).lane(DEP, &[("src/base.txt", "base\n")]).merge(DEP)
    } else {
        repo
    };
    World::new(repo)
}

/// The `(kind, id)` of every action of `next --json`.
fn actions(w: &World) -> Vec<(String, String)> {
    let data = w.ok(&["next"]);
    data["actions"]
        .as_array()
        .expect("next has actions")
        .iter()
        .map(|a| {
            (
                a["kind"].as_str().unwrap_or_default().to_string(),
                a["id"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

fn proposes(a: &[(String, String)], kind: &str, id: &str) -> bool {
    a.iter().any(|(k, i)| k == kind && i == id)
}

#[test]
fn next_proposes_nothing_for_a_slice_whose_dependency_has_not_merged() {
    let w = world(false);
    let a = actions(&w);
    assert!(
        proposes(&a, "brief", DEP),
        "the dependency itself is briefed first: {a:?}"
    );
    for id in [PLANNED, BRIEFED] {
        assert!(
            !a.iter()
                .any(|(k, i)| i == id && matches!(k.as_str(), "brief" | "launch" | "launch_executor")),
            "{id} waits on {DEP}, yet next proposes it: {a:?}"
        );
    }
    let card: Value = w.ok(&["status", "--card"]);
    assert_eq!(card["ready"]["brief"], serde_json::json!([DEP]), "{card:#}");
    assert_eq!(card["ready"]["launch"], serde_json::json!([]), "{card:#}");

    // The text lists the waiting slices after the ranked actions, with what they wait on.
    let text = w.run_in(w.root(), &["next"], &[]).stdout;
    let (ranked, waiting) = text
        .split_once("Waiting on a dependency:\n")
        .expect("a waiting section");
    assert!(ranked.contains(&format!("brief {DEP}")), "{text}");
    assert!(!ranked.contains(PLANNED) && !ranked.contains(BRIEFED), "{text}");
    assert_eq!(
        waiting,
        format!("   {PLANNED} planned, waits on {DEP}\n   {BRIEFED} briefed, waits on {DEP}\n"),
        "{text}"
    );
}

#[test]
fn next_proposes_the_waiting_slices_once_their_dependency_merged() {
    let w = world(true);
    let a = actions(&w);
    assert!(proposes(&a, "brief", PLANNED), "{a:?}");
    assert!(proposes(&a, "launch", BRIEFED), "{a:?}");
    let text = w.run_in(w.root(), &["next"], &[]).stdout;
    assert!(!text.contains("Waiting"), "{text}");
}

/// Runs `caster args` with colour forced, `extra` added and `NO_COLOR` set only when asked.
fn forced(w: &World, args: &[&str], no_color: bool) -> Run {
    let mut cmd = w.cmd(w.root());
    cmd.env_remove("NO_COLOR").env("CLICOLOR_FORCE", "1").args(args);
    if no_color {
        cmd.env("NO_COLOR", "1");
    }
    let out = cmd.output().expect("caster spawns");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn escapes(s: &str) -> usize {
    s.bytes().filter(|b| *b == 0x1b).count()
}

#[test]
fn colour_never_reaches_json_or_no_color_text() {
    let w = world(false);
    let commands: [&[&str]; 4] = [
        &["next"],
        &["status", "--card"],
        &["status", "--full"],
        &["slice", "explain", DEP],
    ];
    let minute = regex::Regex::new(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} UTC").expect("a valid regex");
    let same = |t: &str| minute.replace_all(t, "[at]").into_owned();
    for args in commands {
        let shown = args.join(" ");
        let coloured = forced(&w, args, false);
        assert_eq!(coloured.code, 0, "caster {shown}: {}", coloured.stderr);
        assert!(escapes(&coloured.stdout) > 0, "CLICOLOR_FORCE colours `caster {shown}`");

        let mut json = args.to_vec();
        json.push("--json");
        let j = forced(&w, &json, false);
        assert_eq!(escapes(&j.stdout), 0, "caster {shown} --json: {}", j.stdout);
        j.json();
        let mut jsonl = args.to_vec();
        jsonl.extend(["--format", "jsonl"]);
        assert_eq!(
            escapes(&forced(&w, &jsonl, false).stdout),
            0,
            "caster {shown} --format jsonl"
        );

        let plain = forced(&w, args, true);
        assert_eq!(
            escapes(&plain.stdout),
            0,
            "NO_COLOR wins: caster {shown}: {}",
            plain.stdout
        );
        let mut flag = args.to_vec();
        flag.push("--no-color");
        assert_eq!(
            escapes(&forced(&w, &flag, false).stdout),
            0,
            "caster {shown} --no-color"
        );

        // Colour changes nothing but the escapes (the card's clock minute may move between the two runs).
        assert_eq!(
            same(&strip(&coloured.stdout)),
            same(&plain.stdout),
            "caster {shown}: the coloured text is the plain text"
        );
    }
}

#[test]
fn control_characters_in_a_plan_title_never_reach_the_terminal() {
    // A valid TOML title holding a clear-screen sequence, a bell and a stray red that never closes.
    let w = world_titled(false, "base\\u001b[2J\\u0007 \\u001b[31mred");
    let commands: [&[&str]; 4] = [
        &["slice", "list"],
        &["slice", "explain", DEP],
        &["slice", "show", DEP],
        &["status", "--full"],
    ];
    let palette = regex::Regex::new("\u{1b}\\[(?:0|1|2|31|32|33|36)m").expect("a valid regex");
    for args in commands {
        let shown = args.join(" ");
        let titled = matches!(args, ["slice", "list"] | ["slice", "show", _]);
        let plain = forced(&w, args, true);
        assert_eq!(plain.code, 0, "caster {shown}: {}", plain.stderr);
        if titled {
            assert!(
                plain.stdout.contains("base[2J [31mred"),
                "the title stays readable: {}",
                plain.stdout
            );
        }
        assert_eq!(
            escapes(&plain.stdout),
            0,
            "NO_COLOR: caster {shown}: {:?}",
            plain.stdout
        );
        assert!(!plain.stdout.contains('\u{7}'), "no bell: caster {shown}");

        let coloured = forced(&w, args, false).stdout;
        assert_eq!(
            escapes(&palette.replace_all(&coloured, "")),
            0,
            "only the palette's sequences: caster {shown}: {coloured:?}"
        );
        assert!(!coloured.contains("\u{1b}[2J"), "caster {shown}");
        for line in coloured.lines().filter(|l| l.contains("\u{1b}[31mred")) {
            assert!(
                line.ends_with("\u{1b}[0m"),
                "the stray red closes on its line: {line:?}"
            );
        }

        let data = forced(&w, &[args, &["--json"]].concat(), false).stdout;
        assert_eq!(escapes(&data), 0, "the JSON escapes it: caster {shown}");
        assert!(
            !titled || data.contains("\\u001b[2J"),
            "the data keeps the title: caster {shown}"
        );
    }
}

/// The text without its SGR sequences.
fn strip(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for d in chars.by_ref() {
                if d == 'm' {
                    break;
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// The waiting slices reach the data too (additively): `next --json`, `status --full --json` (what the cockpit
/// reads) and the MCP `next` tool carry each with its stage and what it waits on; with nothing waiting, no key.
#[test]
fn next_json_and_mcp_carry_the_waiting_slices() {
    let want = serde_json::json!([
        {"id": PLANNED, "stage": "planned", "on": [DEP]},
        {"id": BRIEFED, "stage": "briefed", "on": [DEP]},
    ]);
    let w = world(false);
    let next: Value = w.ok(&["next"]);
    assert_eq!(next["waiting"], want, "{next:#}");
    let full: Value = w.ok(&["status", "--full"]);
    assert_eq!(full["waiting"], want, "{full:#}");

    let lines = [
        serde_json::json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "next", "arguments": {}}}),
    ];
    let stdin: String = lines.iter().map(|l| format!("{l}\n")).collect();
    let mut cmd = w.cmd(w.root());
    cmd.args(["mcp", "serve", "--families", "core"]).write_stdin(stdin);
    let out = cmd.output().expect("caster mcp serve spawns");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let reply: Value = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["id"] == 1)
        .expect("the tools/call reply");
    assert_eq!(reply["result"]["structuredContent"]["waiting"], want, "{reply:#}");

    let merged = world(true);
    let next: Value = merged.ok(&["next"]);
    assert!(next.get("waiting").is_none(), "{next:#}");
}
