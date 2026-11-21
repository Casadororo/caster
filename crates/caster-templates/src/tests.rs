//! Unit tests and goldens of the templates: every template renders for every preset, the goldens, line
//! endings, the leak lint of what an executor sees, and the filters.

use super::*;
use caster_contracts::LEAK_TERMS;
use caster_contracts::config::ProjectConfig;
use serde_json::json;

const ID: &str = "acme-api";

/// Rules covering both audiences; the `all` texts pass the leak lint, like the real ones must.
fn sample_rules() -> Value {
    json!([
        {"id": "R-SECRET-01", "tags": ["secrets"], "text": "Never write a secret into a committed file.",
         "why": "", "strength": "hard", "applies_to": ["all"], "audience": "all", "enforced_by": [], "tests": []},
        {"id": "R-GIT-02", "tags": ["git"], "text": "Never skip hooks or swap the hooks directory.",
         "why": "", "strength": "soft", "applies_to": ["all"], "audience": "all", "enforced_by": [], "tests": []},
        {"id": "R-LANE-01", "tags": ["lane"], "text": "", "why": "", "strength": "soft",
         "applies_to": ["lane"], "audience": "all", "enforced_by": [], "tests": []},
        {"id": "R-CLAUDE-01", "tags": ["sessions"], "text": "Agents never start, attach to or resume sessions.",
         "why": "", "strength": "soft", "applies_to": ["all"], "audience": "claude", "enforced_by": [], "tests": []},
    ])
}

fn slice(id: &str) -> Value {
    json!({
        "id": id, "brief_path": format!("docs/process/briefs/{id}.md"), "brief_sha": "3f2a91c0",
        "base": "4be1c07", "picks": [], "packet": format!("Review packet for {id}."),
        "worktree": format!("/work/acme/.wt/{id}"), "fixes": ["src/x.rs:42 - handle the empty input"],
    })
}

/// The `init` context of a preset plus the variables each command-specific template takes.
fn ctx_for(name: &str, preset: &str) -> TemplateCtx {
    let mut c = init_ctx(preset, ID).expect("init ctx");
    c.set("gate.verify_sha8", json!("0123abcd"));
    c.insert("rules", sample_rules());
    match name {
        "process/briefs/_TEMPLATE.md.j2" => {
            c.insert("id", json!("G1-S2"));
            c.insert("title", json!("Parse the config file"));
            c.insert("mode", json!("FULL"));
            c.insert("executor", json!("claude"));
            c.insert("effort", json!("high"));
        }
        "hooks/lfs.sh.j2" | "hooks/passthrough.sh.j2" => c.insert("hook", json!("post-checkout")),
        "lane/contract.md.j2" => {
            c.insert("mode", json!("inline"));
            for (k, v) in slice("G1-S2").as_object().expect("slice") {
                c.insert(k, v.clone());
            }
            c.insert("picks", json!(["9c1e2d4"]));
        }
        "executors/brief.md.j2" => {
            c.insert("id", json!("G1-S2"));
            c.insert("title", json!("Parse the config file"));
            c.insert(
                "body",
                json!("## Goal\nRead `app.toml` into a typed config.\n\n## Acceptance\nThe tests pass.\n"),
            );
            c.insert("branch", json!("kimi/G1-S2"));
            c.insert("run", json!(["cargo test -p parser"]));
        }
        "executors/kimi.block.toml.j2" | "executors/codex.block.toml.j2" => {
            c.insert("guard", json!(r"C:\x\exec home\caster\sandbox-check.exe"));
            c.insert("policy", json!("/x/exec-home/caster/guard-policy.json"));
            c.insert("deny", json!(["Shell(git push*)", "Shell(git config*)"]));
        }
        "executors/launcher.sh.j2" | "executors/launcher.cmd.j2" => {
            c.insert("cli", json!("kimi"));
            c.insert("clone", json!("/x/acme-exec"));
            c.insert(
                "env",
                json!({"HOME": "/x/exec-home/user", "PATH": "/usr/bin:/x/exec-home/caster/bin", "CASTER_SANDBOX": "1"}),
            );
        }
        "owner/board.html.j2" => c.insert(
            "questions",
            json!([
                {"n": 3, "title": "Retry policy", "group": "A. Blocks the milestone",
                 "question": "How often does the client retry?", "context": "Uploads fail <daily>.",
                 "options": [{"key": "a", "text": "never"}, {"key": "b", "text": "three times"}],
                 "default": "b", "blocks": ["G2-S4"], "source": "docs/design.md ~120", "answer": ""},
                {"n": 2, "title": "Log format", "group": "A. Blocks the milestone", "question": "Text or JSON?",
                 "context": "", "options": [], "default": "a", "blocks": [], "source": "", "answer": "b"},
            ]),
        ),
        "workflows/lanes.js.j2" | "workflows/review_fix.js.j2" => {
            c.insert("slices", json!([slice("G1-S2"), slice("G1-S3")]));
        }
        _ => {}
    }
    c
}

fn render_for(name: &str, preset: &str) -> String {
    render(name, &ctx_for(name, preset)).unwrap_or_else(|e| panic!("{name} ({preset}): {e}"))
}

fn redact(text: &str) -> String {
    text.replace(VERSION, "[version]")
}

fn leak_hits(text: &str) -> Vec<&'static str> {
    let lower = text.to_lowercase();
    LEAK_TERMS.iter().copied().filter(|t| lower.contains(t)).collect()
}

#[test]
fn templates_render_for_every_preset() {
    let names = list("");
    assert!(names.len() >= 30, "{names:?}");
    for preset in PRESETS {
        for name in &names {
            let out = render_for(name, preset);
            assert!(!out.trim().is_empty(), "{name} ({preset}) rendered empty");
            assert!(
                !out.contains("{{") && !out.contains("{%"),
                "{name} ({preset}) kept template syntax"
            );
        }
    }
}

#[test]
fn templates_goldens() {
    for name in list("") {
        let key = name.replace(['/', '.'], "_");
        insta::assert_snapshot!(key, redact(&render_for(name, "rust")));
    }
}

#[test]
fn templates_goldens_of_variants() {
    // The generic preset: no gate command yet, so the hook refuses until one is set.
    insta::assert_snapshot!(
        "variant_generic_pre_commit",
        redact(&render_for("hooks/pre-commit.sh.j2", "generic"))
    );
    let spike = ctx_for("process/briefs/_TEMPLATE.md.j2", "rust").with("mode", json!("spike"));
    insta::assert_snapshot!(
        "variant_spike_brief",
        render("process/briefs/_TEMPLATE.md.j2", &spike).unwrap()
    );
    let mut lfs = ctx_for("hooks/pre-push.sh.j2", "rust").with("lfs", json!(true));
    lfs.set("git.hooks_chain", json!([".husky/_", ".git/hooks"]));
    insta::assert_snapshot!(
        "variant_lfs_chained_pre_push",
        redact(&render("hooks/pre-push.sh.j2", &lfs).unwrap())
    );
    let mut steps = ctx_for("hooks/pre-commit.sh.j2", "rust");
    steps.set("gate.verify", json!(["cargo build --locked", "cargo test --locked"]));
    steps.set("gate.fast", json!(""));
    insta::assert_snapshot!(
        "variant_steps_pre_commit",
        redact(&render("hooks/pre-commit.sh.j2", &steps).unwrap())
    );
    let economy = ctx_for("settings.fragment.json", "rust").with("auto_compact_window", json!(200000));
    insta::assert_snapshot!(
        "variant_economy_settings",
        render("settings.fragment.json", &economy).unwrap()
    );
    let mut exec = ctx_for("caster.toml.j2", "node");
    exec.insert(
        "executors",
        json!([{"name": "kimi", "brief_max_words": 300, "tools": ["git", "node", "npm"]}]),
    );
    insta::assert_snapshot!(
        "variant_executor_caster_toml",
        redact(&render("caster.toml.j2", &exec).unwrap())
    );
    let workflow = ctx_for("lane/contract.md.j2", "rust").with("mode", json!("workflow"));
    insta::assert_snapshot!(
        "variant_workflow_contract",
        render("lane/contract.md.j2", &workflow).unwrap()
    );
}

#[test]
fn templates_sh_hooks_have_lf_and_a_shebang() {
    let mut cases = Vec::new();
    for preset in PRESETS {
        for name in list("hooks/") {
            for lfs in [false, true] {
                let mut c = ctx_for(name, preset).with("lfs", json!(lfs));
                c.set("git.hooks_chain", json!([".husky/_", ".git/hooks", "/abs/hooks dir"]));
                cases.push((name, render(name, &c).unwrap()));
            }
        }
    }
    assert!(cases.len() >= 4 * PRESETS.len() * 2);
    for (name, out) in cases {
        assert!(name.ends_with(".sh.j2"), "{name} is not a sh hook");
        assert!(out.starts_with("#!/bin/sh\n"), "{name} lacks the shebang");
        assert!(!out.contains('\r'), "{name} has a CR");
        assert!(out.ends_with("exit $?\n"), "{name} does not end with its exit");
    }
    for name in list("hooks/").into_iter().chain(["hooks/common.part.j2"]) {
        assert!(!source(name).unwrap().contains('\r'), "the source of {name} has a CR");
    }
}

#[test]
fn templates_init_files_pass_git_diff_check() {
    // What `git diff --check` flags in a file init writes: trailing whitespace, or a blank line at the end.
    let mut names = list("process/");
    names.extend([
        "caster.toml.j2",
        "AGENTS.md.j2",
        "CLAUDE.md.j2",
        "gitattributes.fragment",
        "gitignore.fragment",
        "claude.gitignore.fragment",
        "claude.gitattributes.fragment",
    ]);
    assert!(names.len() >= 7 + 7, "{names:?}");
    for name in names {
        for preset in PRESETS {
            let out = render_for(name, preset);
            assert!(out.ends_with('\n'), "{name} ({preset}) does not end with a newline");
            assert!(!out.ends_with("\n\n"), "{name} ({preset}) ends with a blank line");
            for (i, line) in out.lines().enumerate() {
                assert_eq!(
                    line,
                    line.trim_end(),
                    "{name} ({preset}) line {} has trailing whitespace",
                    i + 1
                );
            }
        }
    }
}

#[test]
fn templates_executor_files_contain_no_leak_term() {
    // Everything an executor can see: its brief, its vendor blocks and launchers, and the files of the clone's
    // sparse tree that caster writes (AGENTS.md, the hooks, .gitattributes, .gitignore).
    let mut seen = Vec::new();
    for name in list("executors/") {
        seen.push((name.to_string(), source(name).unwrap().to_string()));
        for preset in PRESETS {
            seen.push((format!("{name} ({preset})"), render_for(name, preset)));
        }
    }
    for name in ["AGENTS.md.j2", "gitattributes.fragment", "gitignore.fragment"]
        .into_iter()
        .chain(list("hooks/"))
    {
        for preset in PRESETS {
            seen.push((format!("{name} ({preset})"), render_for(name, preset)));
        }
    }
    assert!(seen.len() > 40);
    for (what, text) in seen {
        let hits = leak_hits(&text);
        assert!(hits.is_empty(), "{what} contains leak terms {hits:?}");
    }
}

#[test]
fn templates_rules_blocks_split_by_audience() {
    let agents = render_for("AGENTS.md.j2", "rust");
    let claude = render_for("CLAUDE.md.j2", "rust");
    for id in ["R-SECRET-01", "R-GIT-02", "R-LANE-01"] {
        assert!(agents.contains(&format!("**{id}**")), "AGENTS.md lacks {id}");
        assert!(!claude.contains(id), "CLAUDE.md repeats {id}");
    }
    assert!(claude.contains("**R-CLAUDE-01** (soft): Agents never start"));
    assert!(!agents.contains("R-CLAUDE-01"));
    assert!(
        agents.contains("- **R-LANE-01** (soft)\n"),
        "a rule without text shows its ID and strength"
    );
    assert!(claude.starts_with("<!-- >>> caster claude -->\n@AGENTS.md\n"));
    for (text, blocks) in [(&agents, ["agents", "rules"]), (&claude, ["claude", "claude-rules"])] {
        for b in blocks {
            assert_eq!(text.matches(&format!("<!-- >>> caster {b} -->")).count(), 1, "{b}");
            assert_eq!(text.matches(&format!("<!-- <<< caster {b} -->")).count(), 1, "{b}");
        }
    }
}

#[test]
fn templates_rules_blocks_follow_rules_toml() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../methodology/rules.toml");
    let rules = RulesFile::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert!(rules.rule.len() >= 20);
    let ctx = init_ctx("rust", ID).unwrap().with_rules(&rules);
    let agents = render("AGENTS.md.j2", &ctx).unwrap();
    let claude = render("CLAUDE.md.j2", &ctx).unwrap();
    for r in &rules.rule {
        let tag = format!("- **{}** (", r.id);
        let (home, other) = match r.audience {
            caster_contracts::rules::Audience::All => (&agents, &claude),
            _ => (&claude, &agents),
        };
        assert!(home.contains(&tag), "{} missing from its block", r.id);
        assert!(!other.contains(&tag), "{} in the wrong block", r.id);
    }
    // AGENTS.md is in every executor's sparse tree, so the published rules pass the leak lint (§12.4).
    let hits = leak_hits(&agents);
    assert!(hits.is_empty(), "AGENTS.md with the real rules leaks {hits:?}");
}

#[test]
fn templates_caster_toml_parses_into_the_project_config() {
    let default_keys = serde_json::to_value(ProjectConfig::default()).unwrap();
    for preset in PRESETS {
        let mut c = ctx_for("caster.toml.j2", preset);
        c.insert(
            "executors",
            json!([{"name": "kimi", "tools": ["git"], "forbidden_terms": ["acme-internal"]}, {"name": "codex"}]),
        );
        c.set("git.require_private", json!(false));
        let text = render("caster.toml.j2", &c).unwrap();
        let table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{preset}: {e}\n{text}"));
        // Every key the template writes is a key of the config, so a typo cannot pass as a default.
        for (section, v) in &table {
            let known = default_keys
                .get(section)
                .unwrap_or_else(|| panic!("{preset}: unknown section {section}"));
            if section == "executors" {
                continue;
            }
            if let (Some(inner), Some(known)) = (v.as_table(), known.as_object()) {
                for key in inner.keys() {
                    assert!(known.contains_key(key), "{preset}: unknown key {section}.{key}");
                }
            }
        }
        let cfg: ProjectConfig = toml::from_str(&text).unwrap();
        assert_eq!(cfg.project.id, ID);
        assert_eq!(cfg.git.hooks_path, ".caster/hooks");
        assert_eq!(
            cfg.gate.verify,
            caster_contracts::config::GateVerify::Command(preset_gate(preset, "verify"))
        );
        assert_eq!(cfg.gate.fast, preset_gate(preset, "fast"));
        assert!(cfg.executors["kimi"].enabled);
        assert_eq!(cfg.executors["kimi"].forbidden_terms, ["acme-internal"]);
        assert_eq!(cfg.executors["codex"].brief_max_words, 300);
        assert_eq!(cfg.git.require_private, caster_contracts::config::RequirePrivate::Off);
    }
}

fn preset_gate(name: &str, key: &str) -> String {
    preset(name).unwrap()["gate"][key].as_str().unwrap().to_string()
}

#[test]
fn templates_presets_are_complete() {
    for p in PRESETS {
        let v = preset(p).unwrap();
        for path in [["gate", "verify"], ["gate", "fast"], ["merge", "regen"]] {
            assert!(v[path[0]][path[1]].is_string(), "{p}: {path:?}");
        }
        for path in [["gate", "fast_paths"], ["lane", "setup"], ["executor", "tools"]] {
            assert!(v[path[0]][path[1]].is_array(), "{p}: {path:?}");
        }
        let verify = v["gate"]["verify"].as_str().unwrap();
        assert_eq!(
            verify.is_empty(),
            *p == "generic",
            "{p}: only the generic preset leaves verify empty"
        );
    }
    assert_eq!(preset("cobol").unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(init_ctx("cobol", ID).unwrap_err().code, ErrorCode::NotFound);
}

#[test]
fn templates_brief_template_has_every_section() {
    let sections = [
        "Goal",
        "Inputs",
        "Behaviours",
        "Code map",
        "Acceptance",
        "Out of scope",
        "Coordination",
        "Stop rule",
        "Effort",
    ];
    for mode in ["FULL", "spike"] {
        let c = ctx_for("process/briefs/_TEMPLATE.md.j2", "rust").with("mode", json!(mode));
        let out = render("process/briefs/_TEMPLATE.md.j2", &c).unwrap();
        assert!(out.starts_with("# G1-S2: Parse the config file\n<!-- caster mode="));
        assert!(out.contains(&format!("mode={} ", mode.to_uppercase())));
        for s in sections {
            assert_eq!(out.matches(&format!("\n## {s}\n")).count(), 1, "{mode}: {s}");
        }
        let block = out
            .split("```acceptance\n")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        for k in ["run: ", "entry: ", "bar: "] {
            assert!(block.lines().any(|l| l.starts_with(k)), "{mode}: no {k}line");
        }
        assert!(
            !out.lines().any(|l| l.trim_start().starts_with("touches:")),
            "a placeholder touches line"
        );
    }
    // Unfilled, as `caster init` writes `_TEMPLATE.md`.
    let bare = render("process/briefs/_TEMPLATE.md.j2", &init_ctx("rust", ID).unwrap()).unwrap();
    assert!(bare.starts_with("# <ID>: <title>\n<!-- caster mode=FULL executor=claude effort=high -->\n"));
}

#[test]
fn templates_lane_contract_modes() {
    let skill = render("lane/contract.md.j2", &TemplateCtx::new().with("mode", json!("skill"))).unwrap();
    assert!(skill.starts_with("# Lane contract\n"));
    assert!(skill.contains("caster lane setup --id <ID>"));
    let inline = render_for("lane/contract.md.j2", "rust");
    assert!(inline.starts_with(
        "Slice G1-S2. Brief docs/process/briefs/G1-S2.md (sha 3f2a91c0). Base 4be1c07. Picks: 9c1e2d4.\n"
    ));
    assert!(inline.contains("caster lane commit G1-S2 -m"));
    assert!(!inline.contains("<ID>"));
    for text in [&skill, &inline] {
        assert!(text.contains("Slice: "), "the report format");
        for banned in ["git push", "git commit", "SendMessage", "run_in_background: true"] {
            assert!(!text.contains(banned), "the contract names {banned}");
        }
    }
    let err = render("lane/contract.md.j2", &TemplateCtx::new().with("mode", json!("inline"))).unwrap_err();
    assert_eq!(
        err.code,
        ErrorCode::Internal,
        "a named mode without its slice fails: {}",
        err.message
    );
}

#[test]
fn templates_agent_tools_come_from_the_frontmatter() {
    let lane = agent_tools("lane").unwrap();
    assert_eq!(lane[..5], ["Bash", "Read", "Edit", "Write", "Grep"]);
    assert!(
        lane.contains(&"mcp__plugin_caster_team__brief_lint".to_string()),
        "{lane:?}"
    );
    // The lane may ask the owner from an engine step (engine §7): the engine's lane allowlist is this frontmatter.
    // The reviewer's and brief-writer's engine allowlists are the engine's own (`caster_engine::claude::role_tools`).
    assert!(
        lane.contains(&"mcp__plugin_caster_team__ask_add".to_string()),
        "{lane:?}"
    );
    assert_eq!(agent_tools("reviewer").unwrap(), ["Read", "Grep", "Glob", "Bash"]);
    assert_eq!(
        agent_tools("brief-writer").unwrap(),
        ["Read", "Grep", "Glob", "Bash", "Write"]
    );
    // The engine's planner and decider read only (E3).
    assert_eq!(agent_tools("planner").unwrap(), ["Read", "Grep", "Glob"]);
    assert_eq!(agent_tools("decider").unwrap(), ["Read", "Grep", "Glob"]);
    assert_eq!(
        agent_tools("fixer").unwrap_err().code,
        ErrorCode::NotFound,
        "the fixer is not templated"
    );
}

#[test]
fn templates_engine_contracts_name_the_final_output() {
    assert_eq!(
        list(ENGINE_CONTRACTS_PREFIX),
        [
            "engine/brief.md.j2",
            "engine/build.md.j2",
            "engine/decide.md.j2",
            "engine/fix.md.j2",
            "engine/plan.md.j2",
            "engine/review.md.j2"
        ]
    );
    for (kind, output) in [
        ("build", "caster lane report"),
        ("review", "caster review record"),
        ("brief", "caster brief lint"),
        ("plan", "caster slice new --commit"),
        ("decide", "caster review decide"),
        ("fix", "caster lane report"),
    ] {
        let text = engine_contract(kind).unwrap();
        assert!(text.starts_with(&format!("# Engine step: {kind}\n")), "{text}");
        assert!(text.contains("headless") && text.contains(output), "{kind}: {text}");
        assert!(text.contains("never run `claude`"), "{kind}");
        // Engine §7: how to ask, and how to end a turn waiting on the owner.
        assert!(
            text.contains("`ask_add`") && text.contains("`default`"),
            "{kind}: {text}"
        );
        assert!(text.contains("`Status: waiting on Q<n>`"), "{kind}: {text}");
        assert!(text.contains("\"The owner answered:\""), "{kind}: {text}");
        assert!(!text.contains("Never wait for an answer"), "{kind}");
        for banned in ["git push", "SendMessage", "run_in_background"] {
            assert!(!text.contains(banned), "{kind} names {banned}");
        }
    }
    assert!(engine_contract("build").unwrap().contains("ran\n  `caster lane setup`"));
    // E3: the fix step merges the integration branch into the lane and commits through the gate.
    let fix = engine_contract("fix").unwrap();
    assert!(
        fix.contains("`git merge --no-edit <branch>`") && fix.contains("caster lane commit <ID>"),
        "{fix}"
    );
    assert_eq!(engine_contract("merge").unwrap_err().code, ErrorCode::NotFound);
}

#[test]
fn templates_settings_fragment_is_json() {
    let plain: Value = serde_json::from_str(&render_for("settings.fragment.json", "rust")).unwrap();
    let deny = plain["permissions"]["deny"].as_array().unwrap();
    assert!(deny.contains(&json!("Bash(git push *)")));
    assert!(deny.iter().any(|d| d.as_str().unwrap().starts_with("Read(~/.ssh")));
    assert!(plain.get("env").is_none());
    let c = ctx_for("settings.fragment.json", "rust").with("auto_compact_window", json!(200000));
    let economy: Value = serde_json::from_str(&render("settings.fragment.json", &c).unwrap()).unwrap();
    assert_eq!(economy["env"]["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], json!("200000"));
}

#[test]
fn templates_workflow_scripts_have_no_commit_push_or_message() {
    for name in list("workflows/") {
        let out = render_for(name, "rust");
        assert!(out.contains("\nexport const meta = {\n"), "{name}");
        assert!(
            out.contains("phase('Check')") && out.contains("caster owner state --json"),
            "{name}"
        );
        assert!(out.contains("caster brief lint <ID> --json"), "{name}");
        assert!(out.contains(r#"const IDS = ["G1-S2", "G1-S3"]"#), "{name}");
        for banned in [
            "git commit",
            "git push",
            "SendMessage",
            "Date.now",
            "Math.random",
            "run_in_background",
        ] {
            assert!(!out.contains(banned), "{name} contains {banned}");
        }
        let meta = out
            .split("export const meta = ")
            .nth(1)
            .unwrap()
            .split("\n}\n")
            .next()
            .unwrap();
        assert!(
            !meta.contains("${") && !meta.contains('`'),
            "{name}: meta must be a pure literal"
        );
    }
    let lanes = render_for("workflows/lanes.js.j2", "rust");
    assert!(lanes.contains("isolation: 'worktree'"));
    assert!(lanes.contains(r#"prompt: "Slice G1-S2. Brief docs/process/briefs/G1-S2.md (sha 3f2a91c0)."#));
    let review = render_for("workflows/review_fix.js.j2", "rust");
    assert!(review.contains("agentType: 'caster:reviewer'") && review.contains("agentType: 'caster:fixer'"));
    assert!(review.contains(r#"packet: "Review packet for G1-S3.","#));
}

#[test]
fn templates_launchers() {
    let cmd = render_for("executors/launcher.cmd.j2", "rust");
    assert!(cmd.starts_with("@echo off\r\n"));
    assert_eq!(
        cmd.matches('\n').count(),
        cmd.matches("\r\n").count(),
        "every line ends in CRLF"
    );
    assert!(cmd.contains("set \"PATH=/usr/bin:/x/exec-home/caster/bin\"\r\n"));
    let sh = render_for("executors/launcher.sh.j2", "rust");
    // The variables in key order, each value one quoted word.
    assert!(sh.contains(
        "exec env -i \\\n  CASTER_SANDBOX='1' \\\n  HOME='/x/exec-home/user' \\\n  PATH='/usr/bin:/x/exec-home/caster/bin' \\\n"
    ));
    assert!(sh.ends_with("  'kimi' \"$@\"\n"));
}

#[test]
fn templates_vendor_blocks_are_tables_only() {
    for name in ["executors/kimi.block.toml.j2", "executors/codex.block.toml.j2"] {
        let out = render_for(name, "rust");
        let _: toml::Table = toml::from_str(&out).unwrap_or_else(|e| panic!("{name}: {e}"));
        // Appended after a user's own table, a bare key would land inside it: the block opens with a header.
        let first = out
            .lines()
            .find(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .unwrap();
        assert!(first.starts_with('['), "{name} starts with {first:?}");
        assert!(!out.contains(">>> caster"), "{name}: the markers are the installer's");
    }
    // The vendor's hook entries take exactly event, matcher, command and timeout; the guard's arguments ride in
    // the command line, one word per path for whatever shell runs it.
    let kimi: toml::Table = toml::from_str(&render_for("executors/kimi.block.toml.j2", "rust")).unwrap();
    let hooks = kimi["hooks"].as_array().unwrap();
    assert_eq!(hooks.len(), 1);
    let hook = hooks[0].as_table().unwrap();
    assert_eq!(
        hook.keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        ["command", "event", "timeout"].into()
    );
    assert_eq!(hook["event"].as_str(), Some("PreToolUse"));
    assert_eq!(
        hook["command"].as_str(),
        Some(
            r#""C:/x/exec home/caster/sandbox-check.exe" check --policy /x/exec-home/caster/guard-policy.json --format toolcall"#
        )
    );
    let rules = kimi["permission"]["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0]["decision"].as_str(), Some("deny"));
    assert_eq!(rules[1]["pattern"].as_str(), Some("Shell(git config*)"));
    // Appended to a config that already has its own tables, hooks and rules, the file still parses.
    let user = "default_model = \"m\"\n[permission]\ndangerous_command_guard = true\n[[permission.rules]]\n\
                decision = \"ask\"\npattern = \"Shell(rm*)\"\n[[hooks]]\nevent = \"Stop\"\ncommand = \"true\"\n";
    let merged = format!(
        "{user}\n# >>> caster\n{}# <<< caster\n",
        render_for("executors/kimi.block.toml.j2", "rust")
    );
    let merged: toml::Table = toml::from_str(&merged).unwrap();
    assert_eq!(merged["hooks"].as_array().unwrap().len(), 2);
    assert_eq!(merged["permission"]["rules"].as_array().unwrap().len(), 3);
    // No deny patterns: the hook alone.
    let bare = ctx_for("executors/kimi.block.toml.j2", "rust").with("deny", json!([]));
    let bare: toml::Table = toml::from_str(&render("executors/kimi.block.toml.j2", &bare).unwrap()).unwrap();
    assert!(bare.get("permission").is_none());
    // A path no shell would read as one word is refused, not written.
    let evil = ctx_for("executors/kimi.block.toml.j2", "rust").with("guard", json!("/x/$(touch y)/guard"));
    let err = render("executors/kimi.block.toml.j2", &evil).unwrap_err();
    assert!(err.message.contains("one word"), "{}", err.message);
}

#[test]
fn templates_codex_block_wires_the_guard() {
    // Codex's inline hooks: a matcher group under hooks.PreToolUse, its handlers under `hooks`. No matcher means
    // every hooked tool; the handler is a command line, like the kimi block's.
    let codex: toml::Table = toml::from_str(&render_for("executors/codex.block.toml.j2", "rust")).unwrap();
    assert_eq!(
        codex.keys().map(String::as_str).collect::<Vec<_>>(),
        ["hooks"],
        "no profile table (--profile stopped reading them in Codex 0.134.0) and no top-level key"
    );
    let groups = codex["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    let group = groups[0].as_table().unwrap();
    assert!(group.get("matcher").is_none(), "every tool goes through the guard");
    let handlers = group["hooks"].as_array().unwrap();
    assert_eq!(handlers.len(), 1);
    let handler = handlers[0].as_table().unwrap();
    assert_eq!(handler["type"].as_str(), Some("command"));
    assert_eq!(handler["timeout"].as_integer(), Some(10));
    assert_eq!(
        handler["command"].as_str(),
        Some(
            r#""C:/x/exec home/caster/sandbox-check.exe" check --policy /x/exec-home/caster/guard-policy.json --format toolcall"#
        )
    );
    // Appended to a config with its own tables and hooks, the file still parses and keeps both groups.
    let user = "model = \"m\"\n[features]\nhooks = true\n[[hooks.PreToolUse]]\nmatcher = \"^Bash$\"\n\
                [[hooks.PreToolUse.hooks]]\ntype = \"command\"\ncommand = \"true\"\n[sandbox_workspace_write]\n\
                network_access = false\n";
    let merged = format!(
        "{user}\n# >>> caster\n{}# <<< caster\n",
        render_for("executors/codex.block.toml.j2", "rust")
    );
    let merged: toml::Table = toml::from_str(&merged).unwrap();
    assert_eq!(merged["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
    assert_eq!(
        merged["sandbox_workspace_write"]["network_access"].as_bool(),
        Some(false)
    );
    // The deny patterns stay with the guard's policy: config.toml has no deny-rule key.
    let bare = ctx_for("executors/codex.block.toml.j2", "rust").with("deny", json!([]));
    assert_eq!(
        render("executors/codex.block.toml.j2", &bare).unwrap(),
        render_for("executors/codex.block.toml.j2", "rust")
    );
    let evil = ctx_for("executors/codex.block.toml.j2", "rust").with("policy", json!("/x/`id`/p.json"));
    let err = render("executors/codex.block.toml.j2", &evil).unwrap_err();
    assert!(err.message.contains("one word"), "{}", err.message);
}

#[test]
fn templates_shell_word_is_one_word_everywhere() {
    assert_eq!(shell_word("/usr/bin/guard").as_deref(), Some("/usr/bin/guard"));
    assert_eq!(shell_word(r"C:\h\guard.exe").as_deref(), Some("C:/h/guard.exe"));
    assert_eq!(shell_word("/a b/c").as_deref(), Some("\"/a b/c\""));
    assert_eq!(shell_word("it's").as_deref(), Some("\"it's\""));
    for bad in ["", "a\"b", "$HOME/x", "a`b`", "%TEMP%", "a!b", "a\nb"] {
        assert_eq!(shell_word(bad), None, "{bad:?}");
    }
    // sh reads each result back as the original path (with forward slashes).
    for path in ["/a b/c", "/plain/path", r"C:\x y\z.exe"] {
        let word = shell_word(path).unwrap();
        let out = match std::process::Command::new("sh")
            .args(["-c", &format!("printf '%s|' {word}")])
            .output()
        {
            Ok(o) => o,
            Err(e) => {
                eprintln!("sh is not available ({e}); the shell check runs where it is");
                return;
            }
        };
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!("{}|", path.replace('\\', "/"))
        );
    }
}

#[test]
fn templates_board_escapes_html() {
    let out = render_for("owner/board.html.j2", "rust");
    assert!(out.contains("Uploads fail &lt;daily&gt;."));
    assert!(out.contains("<p class=\"summary\">1 open of 2</p>"));
    let open = out.find("id=\"q3\"").unwrap();
    let answered = out.find("id=\"q2\"").unwrap();
    assert!(open < answered, "open questions come first in a group");
    let questions = render_for("owner/questions.md.j2", "rust");
    assert!(questions.starts_with("# Questions\n\nAnswer on the `**Answer:**` line"));
}

#[test]
fn templates_render_is_strict_and_names_the_template() {
    let err = render("caster.toml.j2", &TemplateCtx::new()).unwrap_err();
    assert_eq!(err.code, ErrorCode::Internal);
    assert!(err.message.contains("caster.toml.j2"), "{}", err.message);
    let err = render("nope/missing.j2", &TemplateCtx::new()).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    // A backslash path and the `templates/` prefix name the same template.
    let ctx = ctx_for("hooks/pre-commit.sh.j2", "rust");
    assert_eq!(
        render("templates\\hooks\\pre-commit.sh.j2", &ctx).unwrap(),
        render("hooks/pre-commit.sh.j2", &ctx).unwrap()
    );
}

#[test]
fn templates_list_source_and_output_names() {
    let all = list("");
    let mut sorted = all.clone();
    sorted.sort_unstable();
    assert_eq!(all, sorted);
    assert!(
        all.iter()
            .all(|n| !is_partial(n) && !n.contains('\\') && !n.starts_with('.'))
    );
    assert!(source("hooks/common.part.j2").is_some(), "partials are still sources");
    assert_eq!(
        list("hooks/"),
        [
            "hooks/lfs.sh.j2",
            "hooks/passthrough.sh.j2",
            "hooks/pre-commit.sh.j2",
            "hooks/pre-push.sh.j2"
        ]
    );
    for expected in [
        "caster.toml.j2",
        "AGENTS.md.j2",
        "CLAUDE.md.j2",
        "gitattributes.fragment",
        "gitignore.fragment",
        "claude.gitignore.fragment",
        "settings.fragment.json",
        "lane/contract.md.j2",
        "process/methodology.md.j2",
        "process/STATUS.md.j2",
        "process/DECISIONS.md.j2",
        "process/plan.toml.j2",
        "process/pipeline_log.md.j2",
        "process/briefs/_TEMPLATE.md.j2",
        "process/reviews/README.md.j2",
        "executors/kimi.block.toml.j2",
        "executors/codex.block.toml.j2",
        "executors/brief.md.j2",
        "executors/launcher.cmd.j2",
        "executors/launcher.sh.j2",
        "owner/questions.md.j2",
        "owner/board.html.j2",
        "workflows/lanes.js.j2",
        "workflows/review_fix.js.j2",
    ] {
        assert!(all.contains(&expected), "{expected} is missing");
    }
    assert_eq!(list("presets/").len(), PRESETS.len());
    assert_eq!(output_name("hooks/pre-commit.sh.j2"), "hooks/pre-commit.sh");
    assert_eq!(output_name("gitignore.fragment"), "gitignore.fragment");
}

#[test]
fn templates_ctx_paths() {
    let mut c = TemplateCtx::new().with("gate", json!({"verify": "make test"}));
    c.set("gate.verify_sha8", json!("0123abcd"));
    c.set("a.b.c", json!(1));
    c.set("gate.verify.x", json!(2));
    assert_eq!(c.get("gate.verify_sha8"), Some(&json!("0123abcd")));
    assert_eq!(c.get("a.b.c"), Some(&json!(1)));
    assert_eq!(
        c.get("gate.verify"),
        Some(&json!({"x": 2})),
        "a scalar on the way becomes an object"
    );
    assert_eq!(c.get("gate.nope"), None);
    let rules = RulesFile::parse("[[rule]]\nid = \"R-X-01\"\naudience = \"all\"\n").unwrap();
    assert_eq!(
        TemplateCtx::new().with_rules(&rules).get("rules").unwrap()[0]["id"],
        json!("R-X-01")
    );
}

#[test]
fn templates_case_pattern_expands_double_stars() {
    let p = |globs: &[&str]| case_pattern(&globs.iter().map(|g| (*g).to_string()).collect::<Vec<_>>());
    assert_eq!(p(&["**/*.md", "docs/**"]), "*.md|*/*.md|docs/*");
    assert_eq!(p(&["src/**/test.rs"]), "src/test.rs|src/*/test.rs");
    assert_eq!(p(&["a b/(x)|y;z"]), r"a\ b/\(x\)\|y\;z");
    assert_eq!(p(&["**/x/**/y"]), "x/y|*/x/y|x/*/y|*/x/*/y");
    assert_eq!(p(&["main", "release/*", "main"]), "main|release/*");
    assert_eq!(p(&[]), "");
    assert_eq!(sh_quote("it's"), r"'it'\''s'");
}

#[test]
fn templates_case_pattern_matches_like_the_gate_globs() {
    let pattern = case_pattern(&["**/*.md".to_string(), "docs/**".to_string(), "a b/*.txt".to_string()]);
    let script = format!("case $1 in {pattern}) echo y ;; *) echo n ;; esac");
    let cases = [
        ("README.md", "y"),
        ("deep/dir/notes.md", "y"),
        ("docs/guide/index.html", "y"),
        ("a b/c.txt", "y"),
        ("src/main.rs", "n"),
        ("docsx/a.rs", "n"),
        ("README.mdx", "n"),
    ];
    for (path, want) in cases {
        let out = match std::process::Command::new("sh")
            .args(["-c", &script, "sh", path])
            .output()
        {
            Ok(o) => o,
            Err(e) => {
                eprintln!("sh is not available ({e}); the case-pattern check runs where it is");
                return;
            }
        };
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), want, "{path}");
    }
}

#[test]
fn templates_finish_line_endings() {
    assert_eq!(finish("a.md.j2", "x\r\ny\n".into()), "x\ny\n");
    assert_eq!(finish("executors/launcher.cmd.j2", "x\r\ny\n".into()), "x\r\ny\r\n");
    assert_eq!(normalize("templates\\a\\b.j2"), "a/b.j2");
}

#[test]
fn templates_attr_pattern_anchors_and_quotes() {
    assert_eq!(attr_pattern("caster.toml", ""), "/caster.toml");
    assert_eq!(attr_pattern("./docs/process/", "/**"), "/docs/process/**");
    assert_eq!(attr_pattern(r"docs\process\STATUS.md", ""), "/docs/process/STATUS.md");
    assert_eq!(attr_pattern("notes [old]/*.md", ""), r#""/notes \\[old]/\\*.md""#);
    assert_eq!(attr_pattern("notes[1]", ""), r"/notes\[1]");
    assert_eq!(attr_pattern("a\"b", "/**"), r#""/a\"b/**""#);
}

#[test]
fn templates_gitattributes_fragment_lists_what_init_writes() {
    let lines = |c: &TemplateCtx| -> Vec<String> {
        render("gitattributes.fragment", c)
            .unwrap()
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(str::to_string)
            .collect()
    };
    let c = ctx_for("gitattributes.fragment", "generic");
    let got = lines(&c);
    for l in &got {
        assert!(l.starts_with('/') && l.ends_with(" text eol=lf"), "{l}");
    }
    assert!(!got.iter().any(|l| l.starts_with('*')), "no catch-all rule: {got:?}");
    for want in [
        "/caster.toml",
        "/AGENTS.md",
        "/.gitignore",
        "/.gitattributes",
        "/docs/process/methodology.md",
        "/docs/process/STATUS.md",
        "/docs/process/DECISIONS.md",
        "/docs/process/plan.toml",
        "/docs/process/pipeline_log.md",
        "/docs/process/briefs/**",
        "/docs/process/reviews/**",
        "/.caster/hooks/**",
    ] {
        assert!(
            got.contains(&format!("{want} text eol=lf")),
            "{want} is missing: {got:?}"
        );
    }
    assert_eq!(got.len(), 12, "{got:?}");
    // The files under `.claude/` get their rules from inside it: the root file is visible to executors.
    let inner = render("claude.gitattributes.fragment", &c).unwrap();
    for want in ["/.gitattributes", "/.gitignore", "/settings.json"] {
        assert!(
            inner.contains(&format!("\n{want} text eol=lf\n")),
            "{want} is missing: {inner}"
        );
    }

    // Paths follow `[paths]` and `git.hooks_path`; a path outside the repository (`@ops/`) has no rule.
    let mut c = c;
    c.set("paths.status", json!("STATUS.md"));
    c.set("paths.decisions", json!("@ops/DECISIONS.md"));
    c.set("paths.briefs", json!("process notes/briefs"));
    c.set("git.hooks_path", json!("tools/hooks"));
    let got = lines(&c);
    assert!(got.contains(&"/STATUS.md text eol=lf".to_string()), "{got:?}");
    assert!(
        got.contains(&"\"/process notes/briefs/**\" text eol=lf".to_string()),
        "{got:?}"
    );
    assert!(got.contains(&"/tools/hooks/** text eol=lf".to_string()), "{got:?}");
    assert!(
        !got.iter().any(|l| l.contains("DECISIONS") || l.contains("@ops")),
        "{got:?}"
    );
    assert_eq!(got.len(), 11, "{got:?}");

    // A file of the adopter's that init only merges into keeps its own endings: no rule names it.
    let c = ctx_for("gitattributes.fragment", "generic").with("own_eol", json!(["AGENTS.md", ".gitignore"]));
    let got = lines(&c);
    assert!(got.contains(&"/.gitattributes text eol=lf".to_string()), "{got:?}");
    assert!(
        !got.iter()
            .any(|l| l.starts_with("/AGENTS.md ") || l.starts_with("/.gitignore ")),
        "{got:?}"
    );
    assert_eq!(got.len(), 10, "{got:?}");
    let inner = render(
        "claude.gitattributes.fragment",
        &c.with("own_eol", json!(["settings.json"])),
    )
    .unwrap();
    assert!(inner.contains("\n/.gitignore text eol=lf\n"), "{inner}");
    assert!(!inner.contains("settings.json"), "{inner}");
}
