//! Tests of the committed Claude Code plugin (`plugin/`, `.claude-plugin/`): the hooks file of architecture
//! §10.4, the skills of §10.2, the agents of §10.3, the manifests of §10.1, and the drift of the files generated
//! from `templates/plugin/`.

use super::*;
use caster_contracts::hook::HookEvent;
use gray_matter::Matter;
use gray_matter::engine::YAML;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The MCP server's name in `plugin/.mcp.json`, and so the prefix of every caster tool in Claude Code.
const MCP_PREFIX: &str = "mcp__plugin_caster_team__";

/// The MCP tools of architecture §9.
const MCP_TOOLS: &[&str] = &[
    "status",
    "next",
    "slice",
    "slices",
    "brief_lint",
    "lane_plan",
    "lane_report",
    "gate_last",
    "queue_note",
    "review_packet",
    "review_digest",
    "decide",
    "questions",
    "ask_add",
    "owner_state",
    "budget",
    "quota",
    "cost",
    "recover",
    "doctor",
    "runs",
    "merge_plan",
];

/// The MCP tools a lane may call (architecture §9); the scribe adds `queue_note`.
const LANE_MCP: &[&str] = &["status", "slice", "slices", "brief_lint", "gate_last"];

/// The plugin agents only the engine runs, headless (E3).
const ENGINE_ONLY: &[&str] = &["planner", "decider"];

/// One event of hooks.json: its name, its matchers in order, its handler, its timeout and its `onFailure`.
type HookRow = (
    &'static str,
    &'static [Option<&'static str>],
    HookEvent,
    u64,
    &'static str,
);

/// One agent: its name, model, effort, isolation and tools.
type AgentRow = (
    &'static str,
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    Vec<String>,
);

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A committed file, with CRLF read as LF so a checkout's line-ending conversion changes no result.
fn read(rel: &str) -> String {
    let path = repo().join(rel);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .replace("\r\n", "\n")
}

fn read_json(rel: &str) -> Value {
    serde_json::from_str(&read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The YAML frontmatter of a Markdown file as JSON, and its body.
fn front(rel: &str) -> (Map<String, Value>, String) {
    let parsed = Matter::<YAML>::new()
        .parse::<Value>(&read(rel))
        .unwrap_or_else(|e| panic!("{rel}: bad frontmatter: {e}"));
    let data = match parsed.data {
        Some(Value::Object(m)) => m,
        other => panic!("{rel}: the frontmatter is not a map: {other:?}"),
    };
    (data, parsed.content)
}

fn text<'a>(m: &'a Map<String, Value>, key: &str, file: &str) -> &'a str {
    m.get(key)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{file}: no string {key}"))
}

fn names_in(dir: &str, file_of: impl Fn(&Path) -> Option<String>) -> BTreeSet<String> {
    std::fs::read_dir(repo().join(dir))
        .unwrap_or_else(|e| panic!("{dir}: {e}"))
        .filter_map(|e| file_of(&e.ok()?.path()))
        .collect()
}

/// A plain matcher alternation (`Bash|PowerShell`), optionally ending in `.*` for a tool-name prefix.
fn plain_matcher(m: &str) -> bool {
    m.split('|').all(|alt| {
        let alt = alt.strip_suffix(".*").unwrap_or(alt);
        !alt.is_empty() && alt.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The fields no hooks.json object may carry, at any depth.
fn forbidden_fields(v: &Value, at: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, child) in m {
                let here = format!("{at}.{k}");
                if ["async", "asyncRewake", "if"].contains(&k.as_str()) {
                    out.push(here.clone());
                }
                forbidden_fields(child, &here, out);
            }
        }
        Value::Array(items) => {
            for (i, child) in items.iter().enumerate() {
                forbidden_fields(child, &format!("{at}[{i}]"), out);
            }
        }
        _ => {}
    }
}

#[test]
fn hooks_json_has_no_async() {
    let doc = read_json("plugin/hooks/hooks.json");
    let top = doc.as_object().expect("an object");
    assert!(
        top.keys().all(|k| k == "hooks" || k == "description"),
        "events go under the top-level hooks key: {:?}",
        top.keys().collect::<Vec<_>>()
    );
    let mut bad = Vec::new();
    forbidden_fields(&doc, "", &mut bad);
    assert!(bad.is_empty(), "async, asyncRewake or if fields: {bad:?}");

    // Architecture §10.4: each event, its matchers, its handler, its timeout, and onFailure blocking only where
    // a failed hook must stop the tool call.
    let expected: &[HookRow] = &[
        (
            "SessionStart",
            &[Some("startup|resume|clear|compact|fork")],
            HookEvent::SessionStart,
            10,
            "continue",
        ),
        ("UserPromptSubmit", &[None], HookEvent::UserPrompt, 5, "continue"),
        (
            "PreToolUse",
            &[
                Some("Bash|PowerShell"),
                Some("Edit|Write|MultiEdit|NotebookEdit"),
                Some("Read|Grep|Glob"),
                Some("Agent|Task"),
                Some("Workflow"),
                Some("SendMessage"),
                Some("mcp__plugin_caster_team__.*"),
            ],
            HookEvent::PreToolUse,
            10,
            "block",
        ),
        ("PostToolUse", &[Some("Bash")], HookEvent::PostCommit, 10, "continue"),
        ("SubagentStart", &[None], HookEvent::SubagentStart, 5, "continue"),
        ("SubagentStop", &[None], HookEvent::SubagentStop, 15, "continue"),
        ("StopFailure", &[None], HookEvent::StopFailure, 5, "continue"),
        ("PreCompact", &[None], HookEvent::PreCompact, 10, "continue"),
    ];
    let events = doc["hooks"].as_object().expect("the event map");
    assert_eq!(
        events.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        expected.iter().map(|e| e.0).collect::<BTreeSet<_>>(),
        "the events of §10.4"
    );
    for (event, matchers, handler, timeout, on_failure) in expected {
        assert_eq!(handler.event_name(), *event, "the contract names {event} the same way");
        let groups = events[*event]
            .as_array()
            .unwrap_or_else(|| panic!("{event}: not an array"));
        let found: Vec<Option<&str>> = groups
            .iter()
            .map(|g| g.get("matcher").and_then(Value::as_str))
            .collect();
        assert_eq!(&found, matchers, "{event}: matchers");
        for g in groups {
            if let Some(m) = g.get("matcher").and_then(Value::as_str) {
                assert!(plain_matcher(m), "{event}: {m:?} is not a plain alternation");
            }
            let entries = g["hooks"]
                .as_array()
                .unwrap_or_else(|| panic!("{event}: no hooks array"));
            assert_eq!(entries.len(), 1, "{event}: one handler per matcher");
            let entry = &entries[0];
            let keys: BTreeSet<&str> = entry.as_object().unwrap().keys().map(String::as_str).collect();
            assert_eq!(
                keys,
                BTreeSet::from(["type", "command", "args", "timeout", "onFailure"]),
                "{event}: exec form with an explicit timeout and onFailure"
            );
            assert_eq!(entry["type"], "command", "{event}");
            assert_eq!(entry["command"], "caster", "{event}: the binary alone, exec form");
            assert_eq!(entry["args"], json!(["hook", handler.handler()]), "{event}");
            assert_eq!(entry["timeout"], json!(timeout), "{event}");
            assert_eq!(entry["onFailure"], json!(on_failure), "{event}");
        }
    }
}

#[test]
fn the_plugin_has_no_orchestrate_skill_and_no_merger_agent() {
    for path in [
        "plugin/skills/orchestrate/SKILL.md",
        "plugin/skills/merge-contract/SKILL.md",
        "plugin/agents/merger.md",
    ] {
        assert!(!repo().join(path).is_file(), "{path} still exists");
    }
}

#[test]
fn plugin_files_match_their_templates() {
    let files = plugin_files().unwrap();
    let mut generated: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
    generated.sort_unstable();
    assert_eq!(
        generated,
        [
            "agents/brief-writer.md",
            "agents/decider.md",
            "agents/lane.md",
            "agents/planner.md",
            "agents/reviewer.md",
            "skills/brief/SKILL.md",
            "skills/lane-contract/SKILL.md",
            "skills/review-contract/SKILL.md",
        ]
    );
    let mut drift = Vec::new();
    for (path, want) in &files {
        assert!(!want.contains('\r'), "{path} renders with a CR");
        assert!(
            want.contains("<!-- Generated from templates/"),
            "{path} does not say it is generated"
        );
        if read(&format!("plugin/{path}")) != *want {
            drift.push(path.as_str());
        }
    }
    assert!(
        drift.is_empty(),
        "plugin files differ from their templates: {drift:?}; run \
         `cargo run -p caster-templates --example render -- plugin plugin`"
    );
    // The single source: the lane agent, the lane-contract skill, the --inline prompt and the workflow step all
    // carry the same contract text.
    let contract = render("lane/contract.md.j2", &TemplateCtx::new().with("mode", json!("skill"))).unwrap();
    for path in ["agents/lane.md", "skills/lane-contract/SKILL.md"] {
        let (_, text) = files.iter().find(|(p, _)| p == path).unwrap();
        assert!(text.ends_with(&contract), "{path} does not end with the lane contract");
    }
}

#[test]
fn plugin_skills_follow_the_skill_rules() {
    // name -> (disable-model-invocation, user-invocable)
    let expected: &[(&str, bool, bool)] = &[
        ("adopt", true, true),
        ("brief", false, true),
        ("caster", false, true),
        ("go", true, true),
        ("hire", true, true),
        ("hold", true, true),
        ("lane-contract", false, false),
        ("recover", true, true),
        ("review-contract", false, false),
        ("signoff", true, true),
    ];
    let dirs = names_in("plugin/skills", |p| {
        p.join("SKILL.md")
            .is_file()
            .then(|| p.file_name()?.to_str().map(str::to_string))
            .flatten()
    });
    assert_eq!(
        dirs,
        expected.iter().map(|e| e.0.to_string()).collect::<BTreeSet<_>>(),
        "the 10 skills of §10.2 and §9 (hire)"
    );
    let mut listing_bytes = 0;
    for (name, no_model, user) in expected {
        let file = format!("plugin/skills/{name}/SKILL.md");
        let (m, body) = front(&file);
        assert_eq!(text(&m, "name", &file), *name, "{file}: name");
        let description = text(&m, "description", &file);
        let when = m.get("when_to_use").and_then(Value::as_str).unwrap_or("");
        let chars = description.chars().count() + when.chars().count();
        assert!(chars <= 1000, "{file}: description + when_to_use is {chars} characters");
        assert!(description.contains("Not for"), "{file}: no negative trigger");
        assert!(
            !description.contains(['<', '>']),
            "{file}: angle brackets show escaped in the skill listing"
        );
        let first = body.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        assert!(
            first.starts_with("When not to use: "),
            "{file}: the body begins with {first:?}"
        );
        let lines = read(&file).lines().count();
        assert!(lines <= 300, "{file}: {lines} lines");
        let flag = |k: &str| m.get(k).and_then(Value::as_bool);
        assert_eq!(
            flag("disable-model-invocation").unwrap_or(false),
            *no_model,
            "{file}: disable-model-invocation"
        );
        assert_eq!(flag("user-invocable").unwrap_or(true), *user, "{file}: user-invocable");
        if !no_model {
            listing_bytes += format!("- caster:{name}: {description} {when}\n").len();
        }
        for (k, v) in &m {
            assert!(
                [
                    "name",
                    "description",
                    "when_to_use",
                    "argument-hint",
                    "disable-model-invocation",
                    "user-invocable"
                ]
                .contains(&k.as_str()),
                "{file}: unexpected field {k}"
            );
            assert!(!v.is_null(), "{file}: {k} is empty");
        }
        // Every file the body links to exists.
        for link in body.split("](").skip(1) {
            let target = link.split(')').next().unwrap();
            if !target.contains("://") && !target.starts_with('#') {
                let linked = repo().join(format!("plugin/skills/{name}/{target}"));
                assert!(linked.is_file(), "{file}: {target} does not exist");
            }
        }
    }
    let tokens = listing_bytes.div_ceil(4);
    assert!(tokens <= 1500, "the skill listing is about {tokens} tokens");
    // The router's references are all linked from it.
    let refs = names_in("plugin/skills/caster/references", |p| {
        p.file_name()?.to_str().map(str::to_string)
    });
    assert_eq!(refs.len(), 5, "{refs:?}");
    let router = read("plugin/skills/caster/SKILL.md");
    for r in &refs {
        assert!(router.contains(&format!("](references/{r})")), "{r} is not linked");
    }
}

#[test]
fn hire_skill_prints_only_the_owner_command() {
    let body = read("plugin/skills/hire/SKILL.md");
    assert!(body.contains("caster specialist hire <id> --from build/hire/<id>"));
    assert!(body.contains("`build/hire/<id>/`"));
    assert!(body.contains("you never write `caster.toml` or `specialists/`"));
    assert!(body.contains("you never run `caster specialist hire`"));
    assert!(!body.contains("allowed-tools"), "the skill grants no tool");
    assert!(
        !body.lines().any(|l| l.trim_start().starts_with("!`")),
        "no shell injection"
    );
}

#[test]
fn plugin_agents_have_the_frontmatter_of_the_design() {
    let base = |names: &[&str]| names.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    let mcp = |tools: &[&str]| tools.iter().map(|t| format!("{MCP_PREFIX}{t}")).collect::<Vec<_>>();
    let lane_tools = [
        base(&["Bash", "Read", "Edit", "Write", "Grep", "Glob", "WebFetch", "WebSearch"]),
        mcp(LANE_MCP),
        mcp(&["ask_add"]),
    ]
    .concat();
    let scribe_tools = [base(&["Bash", "Read", "Write"]), mcp(LANE_MCP), mcp(&["queue_note"])].concat();
    // An engine step's role may ask (engine §7); one whose step returns structured output also gets the tool
    // `--json-schema` adds, as a session run with `--agent` gets no tool outside the agent's `tools:`.
    let asks = |tools: &[&str]| [base(tools), mcp(&["ask_add"])].concat();
    let answers = |tools: &[&str]| [base(tools), base(&["StructuredOutput"]), mcp(&["ask_add"])].concat();
    // name -> (model, effort, isolation, tools)
    let expected: Vec<AgentRow> = vec![
        (
            "brief-writer",
            "sonnet",
            None,
            None,
            answers(&["Read", "Grep", "Glob", "Bash", "Write"]),
        ),
        ("decider", "sonnet", None, None, answers(&["Read", "Grep", "Glob"])),
        ("digest", "haiku", None, None, base(&["Read", "Grep", "Glob", "Bash"])),
        (
            "fixer",
            "opus",
            Some("medium"),
            None,
            asks(&["Bash", "Read", "Edit", "Write", "Grep", "Glob"]),
        ),
        ("lane", "opus", Some("high"), Some("worktree"), lane_tools),
        ("planner", "sonnet", None, None, answers(&["Read", "Grep", "Glob"])),
        (
            "reviewer",
            "sonnet",
            None,
            None,
            answers(&["Read", "Grep", "Glob", "Bash"]),
        ),
        ("scribe", "haiku", None, None, scribe_tools),
    ];
    let files = names_in("plugin/agents", |p| {
        (p.extension()? == "md").then(|| p.file_stem()?.to_str().map(str::to_string))?
    });
    assert_eq!(
        files,
        expected.iter().map(|e| e.0.to_string()).collect::<BTreeSet<_>>(),
        "the 8 agents of §10.3"
    );
    let colors = ["red", "blue", "green", "yellow", "purple", "orange", "pink", "cyan"];
    let mut seen_colors = BTreeSet::new();
    for (name, model, effort, isolation, tools) in &expected {
        let file = format!("plugin/agents/{name}.md");
        let (m, body) = front(&file);
        assert_eq!(text(&m, "name", &file), *name);
        assert!(!name.contains(':'), "{file}: the plugin adds the caster: prefix");
        assert_eq!(text(&m, "model", &file), *model, "{file}: model");
        assert_eq!(m.get("effort").and_then(Value::as_str), *effort, "{file}: effort");
        assert_eq!(
            m.get("isolation").and_then(Value::as_str),
            *isolation,
            "{file}: isolation"
        );
        let listed: Vec<String> = text(&m, "tools", &file)
            .split(',')
            .map(|t| t.trim().to_string())
            .collect();
        assert_eq!(&listed, tools, "{file}: tools");
        for t in listed.iter().filter_map(|t| t.strip_prefix("mcp__")) {
            let tool = t
                .strip_prefix("plugin_caster_team__")
                .unwrap_or_else(|| panic!("{file}: {t}"));
            assert!(MCP_TOOLS.contains(&tool), "{file}: no MCP tool named {tool}");
        }
        let description = text(&m, "description", &file);
        assert!(description.contains("Not for"), "{file}: no negative trigger");
        // The engine's planner and decider run only headless (E3), where no color shows: they take none, and the
        // eight colors stay with the agents an interactive session shows.
        if ENGINE_ONLY.contains(name) {
            assert!(!m.contains_key("color"), "{file}: an engine-only agent has no color");
        } else {
            let color = text(&m, "color", &file).to_string();
            assert!(colors.contains(&color.as_str()), "{file}: color {color}");
            assert!(seen_colors.insert(color.clone()), "{file}: color {color} is taken");
        }
        // Plugin agents ignore these, and V2 is unverified: the contract is inline, so no skills field.
        for ignored in ["permissionMode", "hooks", "mcpServers", "initialPrompt", "skills"] {
            assert!(!m.contains_key(ignored), "{file}: {ignored}");
        }
        assert!(body.trim().len() > 200, "{file}: the body holds the agent's contract");
    }
    assert_eq!(text(&front("plugin/agents/reviewer.md").0, "color", "reviewer"), "blue");
    assert_eq!(text(&front("plugin/agents/lane.md").0, "color", "lane"), "green");
}

#[test]
fn plugin_manifests_agree_with_the_crate() {
    let plugin = read_json("plugin/.claude-plugin/plugin.json");
    assert_eq!(plugin["name"], "caster");
    assert_eq!(plugin["version"], VERSION, "the plugin version is the crate version");
    for component in ["skills", "agents", "hooks", "mcpServers", "commands"] {
        assert!(
            plugin.get(component).is_none(),
            "{component}: the default layout is discovered, so a key would register it twice"
        );
    }
    let market = read_json(".claude-plugin/marketplace.json");
    assert_eq!(market["name"], "caster-team");
    assert!(
        market["description"].is_string(),
        "validate --strict wants a description"
    );
    let entries = market["plugins"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["name"], "caster");
    assert_eq!(entries[0]["source"], "./plugin");
    assert_eq!(entries[0]["version"], VERSION);
    // The README's install commands name this repository and this marketplace: `--marketplace <owner/repo>`
    // (Claude Code 2.1.275 or later), or `marketplace add <owner/repo>` then `install <plugin>@<marketplace>`.
    let source = plugin["repository"]
        .as_str()
        .and_then(|r| r.strip_prefix("https://github.com/"))
        .expect("a GitHub repository");
    let readme = read("plugin/README.md");
    for line in [
        format!("/plugin install caster --marketplace {source}"),
        format!("/plugin marketplace add {source}"),
        format!("/plugin install caster@{}", market["name"].as_str().unwrap()),
    ] {
        assert!(readme.lines().any(|l| l == line), "plugin/README.md lacks `{line}`");
    }
    let mcp = read_json("plugin/.mcp.json");
    assert_eq!(
        mcp,
        json!({"mcpServers": {"team": {"command": "caster", "args": ["mcp", "serve"]}}}),
        "the server name gives the tool prefix {MCP_PREFIX}"
    );
    // Nothing in the plugin names a tool of another server, or a tool the server does not have.
    for dir in ["plugin/agents", "plugin/skills"] {
        for entry in walk(&repo().join(dir)) {
            let body = std::fs::read_to_string(&entry).unwrap();
            for hit in body.split("mcp__").skip(1) {
                let name: String = hit
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                let tool = name
                    .strip_prefix("plugin_caster_team__")
                    .unwrap_or_else(|| panic!("{}: mcp__{name}", entry.display()));
                assert!(MCP_TOOLS.contains(&tool), "{}: mcp__{name}", entry.display());
            }
        }
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[test]
fn plugin_skill_evals_cover_the_router() {
    let cases = names_in("evals/skills/caster", |p| {
        p.join("prompt.md")
            .is_file()
            .then(|| p.file_name()?.to_str().map(str::to_string))
            .flatten()
    });
    let trigger = cases.iter().filter(|c| c.starts_with("trigger-")).count();
    let no_trigger = cases.iter().filter(|c| c.starts_with("no-trigger-")).count();
    assert_eq!((trigger, no_trigger, cases.len()), (4, 5, 9), "{cases:?}");
    for case in &cases {
        let file = format!("evals/skills/caster/{case}/prompt.md");
        let (m, body) = front(&file);
        assert!(!body.trim().is_empty(), "{file}: no prompt");
        assert_eq!(
            m["plugins"],
            json!(["../../../../plugin"]),
            "{file}: the plugin under test"
        );
        let tag = if case.starts_with("trigger-") {
            "trigger"
        } else {
            "no-trigger"
        };
        assert_eq!(m["tags"], json!([tag]), "{file}");
        let grader = if tag == "trigger" { "skill-fired" } else { "no-skill" };
        let (g, _) = front(&format!("evals/skills/caster/{case}/graders/{grader}.md"));
        assert_eq!(g["type"], "tool_used");
        assert_eq!(g["tool"], "Skill");
        let pattern = regex::Regex::new(g["input_match"].as_str().unwrap()).unwrap();
        assert!(pattern.is_match(r#"{"skill":"caster:caster"}"#) && pattern.is_match(r#"{"skill":"caster"}"#));
        assert!(!pattern.is_match(r#"{"skill":"caster:brief"}"#));
        if tag == "no-trigger" {
            assert_eq!(
                (g["min"].clone(), g["max"].clone(), g["arm"].clone()),
                (json!(0), json!(0), json!("both"))
            );
        }
    }
}
