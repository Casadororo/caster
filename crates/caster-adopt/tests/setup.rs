//! `caster setup` against `FakePlugins`, and `caster uninstall --scope machine` (architecture §10.1, §16).

mod common;

use caster_adopt::{LOCAL_MARKETPLACE, SetupOp, marketplace_dir, materialised_version, plugin_version};
use caster_contracts::ErrorCode;
use caster_contracts::adopt::{PluginInfo, Scope};
use caster_contracts::input::{InitInput, PluginMode, PresetArg, SetupInput, UninstallScope};
use caster_op::fakes::{FakePlugins, PluginCall};
use caster_op::{Capabilities, EnvFacts, Op, Registry};
use common::{World, plan_lines};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// A world with an adopted project (rust preset).
fn adopted(plugins: FakePlugins) -> World {
    let w = World::with_plugins(plugins);
    w.init(PresetArg::Rust);
    w
}

fn installed(version: &str) -> PluginInfo {
    let mut p = PluginInfo::default();
    p.name = "caster".into();
    p.marketplace = LOCAL_MARKETPLACE.into();
    p.version = version.into();
    p.scope = Scope::Local;
    p.enabled = true;
    p
}

fn json_file(p: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

#[test]
fn adopt_setup_local_materialises_and_installs() {
    let w = adopted(FakePlugins::new());
    let ctx = w.ctx();
    let out = w.setup(PluginMode::Local, false).unwrap();
    assert_eq!(out.plugin_mode, "local");
    assert!(out.result.is_some());
    let market = marketplace_dir(&ctx.user);
    assert!(
        market.starts_with(&w.ops_root),
        "the machine dir follows the configured ops root"
    );

    // The calls: list, marketplace add (user scope, the materialised dir), install at local scope in the project.
    let calls = w.plugins.calls();
    assert_eq!(calls[0], PluginCall::Installed);
    assert!(
        matches!(&calls[1], PluginCall::MarketplaceAdd { source, scope: Scope::User } if Path::new(source) == market),
        "{calls:?}"
    );
    match &calls[2] {
        PluginCall::Install { plugin, scope, cwd } => {
            assert_eq!(plugin, "caster@caster-local");
            assert_eq!(*scope, Scope::Local);
            assert!(caster_op::same_path(cwd, w.root()));
        }
        other => panic!("expected an install, got {other:?}"),
    }
    assert_eq!(out.plugin.as_ref().map(|p| p.name.as_str()), Some("caster"));

    // The tree-hash version, in both manifests.
    let version = plugin_version();
    assert!(version.starts_with(&format!("{}+", caster_adopt::CRATE_VERSION)));
    assert_eq!(materialised_version(&market).as_deref(), Some(version.as_str()));
    let manifest = json_file(&market.join("plugin/.claude-plugin/plugin.json"));
    assert_eq!(manifest["version"], json!(version));
    assert_eq!(
        json_file(&market.join(".claude-plugin/marketplace.json"))["name"],
        LOCAL_MARKETPLACE
    );

    // Absolute command paths: the running binary, in .mcp.json and every hooks.json entry.
    let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
    let mcp = json_file(&market.join("plugin/.mcp.json"));
    for s in mcp["mcpServers"].as_object().unwrap().values() {
        assert_eq!(s["command"], json!(exe));
        assert!(Path::new(s["command"].as_str().unwrap()).is_absolute());
    }
    let hooks = json_file(&market.join("plugin/hooks/hooks.json"));
    for groups in hooks["hooks"].as_object().unwrap().values() {
        for g in groups.as_array().unwrap() {
            for e in g["hooks"].as_array().unwrap() {
                assert_eq!(e["command"], json!(exe));
            }
        }
    }

    // The user config and the ops dir.
    let user: toml::Table = std::fs::read_to_string(&w.user_file).unwrap().parse().unwrap();
    assert_eq!(user["schema"].as_integer(), Some(1));
    let entry = &user["projects"]["work"];
    assert!(caster_op::same_path(
        Path::new(entry["repo"].as_str().unwrap()),
        w.root()
    ));
    assert_eq!(entry["orchestrator"].as_str(), Some("auto"));
    assert!(w.ops_root.join("work").is_dir());
    // Paths in outputs are written with `/` on every OS.
    assert_eq!(
        out.ops_dir,
        w.ops_root.join("work").to_string_lossy().replace('\\', "/")
    );
}

#[test]
fn adopt_setup_rerun_is_quiet_when_current() {
    let w = adopted(FakePlugins::new().with_installed(vec![installed(&plugin_version())]));
    w.setup(PluginMode::Local, false).unwrap();
    let first = w.plugins.calls().len();
    let again = w.setup(PluginMode::Local, false).unwrap();
    assert!(again.plan.steps.is_empty(), "{:?}", plan_lines(&again.plan));
    assert!(again.result.is_none());
    assert_eq!(
        w.plugins.calls()[first..],
        [PluginCall::Installed],
        "a current plugin is left alone"
    );
}

#[test]
fn adopt_setup_reinstalls_a_disabled_plugin() {
    // Installed for this project at the current version, but disabled: its local settings were lost (a folder
    // deleted and made again at the same path). Setup reinstalls it, which enables it; no update is needed.
    let mut disabled = installed(&plugin_version());
    disabled.enabled = false;
    let w = adopted(FakePlugins::new().with_installed(vec![disabled]));
    w.setup(PluginMode::Local, false).unwrap();
    let names: Vec<&str> = w
        .plugins
        .calls()
        .iter()
        .map(|c| match c {
            PluginCall::Installed => "installed",
            PluginCall::Update { .. } => "update",
            PluginCall::Uninstall { .. } => "uninstall",
            PluginCall::Install { .. } => "install",
            _ => "other",
        })
        .collect();
    assert!(!names.contains(&"update"), "{names:?}");
    let at = names.iter().position(|n| *n == "uninstall").expect("a reinstall");
    assert_eq!(names[at + 1], "install", "{names:?}");
}

#[test]
fn adopt_setup_reinstalls_on_a_tree_hash_change() {
    let w = adopted(FakePlugins::new().with_installed(vec![installed("0.1.0+00000000")]));
    w.setup(PluginMode::Local, false).unwrap();
    let calls = w.plugins.calls();
    let names: Vec<&str> = calls
        .iter()
        .map(|c| match c {
            PluginCall::Installed => "installed",
            PluginCall::Update { .. } => "update",
            PluginCall::Uninstall { .. } => "uninstall",
            PluginCall::Install { .. } => "install",
            PluginCall::MarketplaceAdd { .. } => "marketplace_add",
            _ => "other",
        })
        .collect();
    // Update first; the fake's installed copy keeps the old version (fact V17's failure), so it reinstalls. The
    // last read is the output's plugin facts.
    assert_eq!(
        names,
        ["installed", "update", "installed", "uninstall", "install", "installed"]
    );
    assert!(calls.contains(&PluginCall::Update {
        plugin: "caster@caster-local".into()
    }));
}

#[test]
fn adopt_setup_github_and_none() {
    let w = adopted(FakePlugins::new());
    let out = w.setup(PluginMode::Github, false).unwrap();
    assert_eq!(out.plugin_mode, "github");
    let calls = w.plugins.calls();
    assert!(calls.contains(&PluginCall::MarketplaceAdd {
        source: "Casadororo/caster".into(),
        scope: Scope::Project
    }));
    assert!(calls.iter().any(
        |c| matches!(c, PluginCall::Install { plugin, scope: Scope::Project, .. } if plugin == "caster@caster-team")
    ));
    assert!(!marketplace_dir(&w.ctx().user).exists(), "nothing materialised");

    let w = adopted(FakePlugins::new());
    let out = w.setup(PluginMode::None, false).unwrap();
    assert!(out.plugin.is_none());
    assert!(w.plugins.calls().is_empty(), "no plugin call at all");
    assert!(w.user_file.is_file());
}

#[test]
fn adopt_setup_economy_profile_at_project_scope() {
    let w = adopted(FakePlugins::new());
    w.setup(PluginMode::None, true).unwrap();
    let v: Value = serde_json::from_str(&w.read(".claude/settings.json").unwrap()).unwrap();
    assert_eq!(v["env"]["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], json!("200000"));
    assert!(v["permissions"]["deny"].is_array(), "init's entries stay");
    w.uninstall(UninstallScope::Machine).unwrap();
    let v: Value = serde_json::from_str(&w.read(".claude/settings.json").unwrap()).unwrap();
    assert!(v.get("env").is_none(), "the economy entry went with the machine scope");
    assert!(v["permissions"]["deny"].is_array());
}

#[test]
fn adopt_uninstall_machine_removes_what_setup_added() {
    let w = adopted(FakePlugins::new());
    std::fs::create_dir_all(w.user_file.parent().unwrap()).unwrap();
    let mine = "schema = 1\n\n[quota]\nclaude = false\n";
    std::fs::write(&w.user_file, mine).unwrap();
    w.setup(PluginMode::Local, false).unwrap();
    let market = marketplace_dir(&w.ctx().user);
    assert!(market.join("plugin").is_dir());
    let before = w.plugins.calls().len();

    let out = w.uninstall(UninstallScope::Machine).unwrap();
    assert_eq!(out.scope, "machine");
    assert!(out.result.is_some());
    assert_eq!(
        std::fs::read_to_string(&w.user_file).unwrap(),
        mine,
        "the owner's user config is back"
    );
    assert!(!market.exists(), "the materialised marketplace is gone");
    let calls = &w.plugins.calls()[before..];
    assert!(calls.iter().any(|c| matches!(c, PluginCall::Uninstall { plugin, scope: Scope::Local, .. } if plugin == "caster@caster-local")), "{calls:?}");
    assert!(calls.contains(&PluginCall::MarketplaceRemove {
        name: LOCAL_MARKETPLACE.into()
    }));
    assert!(w.read("caster.toml").is_some(), "the project scope is untouched");

    // A user config setup created is removed whole.
    let w = adopted(FakePlugins::new());
    w.setup(PluginMode::None, false).unwrap();
    assert!(w.user_file.is_file());
    w.uninstall(UninstallScope::Machine).unwrap();
    assert!(!w.user_file.exists());
}

#[test]
fn adopt_setup_needs_a_project_and_refuses_in_a_sandbox() {
    let w = World::new();
    let e = w.setup(PluginMode::Local, false).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigMissing);

    let w = adopted(FakePlugins::new());
    let mut r = Registry::new();
    caster_adopt::register(&mut r);
    let mut ctx = w.ctx();
    let mut vars: BTreeMap<String, String> = ctx.env.vars.clone();
    vars.insert("CASTER_SANDBOX".into(), "1".into());
    ctx.env = EnvFacts::from_vars(vars, false, false);
    ctx.caps = Capabilities::compute(&ctx.env, &ctx.cwd, &ctx.user);
    let e = r.run_json(&ctx, "setup", json!({})).unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityDenied);
    assert!(w.plugins.calls().is_empty());

    // Plan mode: the plan, no write and no plugin change.
    let mut ctx = w.ctx();
    ctx.opts.plan = true;
    let rendered = r.run_json(&ctx, "setup", json!({"plugin": "local"})).unwrap();
    assert!(rendered.json["result"].is_null());
    assert!(!w.user_file.exists());
    assert!(w.plugins.calls().iter().all(|c| *c == PluginCall::Installed));
    let _ = SetupOp::NAME;
    let _ = SetupInput::default();
}

#[test]
fn adopt_setup_second_project_shares_the_marketplace() {
    let a = adopted(FakePlugins::new());
    a.setup(PluginMode::Local, false).unwrap();
    let market = marketplace_dir(&a.ctx().user);

    // A second repository on the same machine: A's local-scope installation is listed, but it is A's.
    let b = a.beside();
    let mut input = InitInput::default();
    input.preset = PresetArg::Rust;
    input.id = Some("other".into());
    b.init_with(&b.ctx(), input).unwrap();
    let mark = a.plugins.calls().len();
    b.setup(PluginMode::Local, false).unwrap();
    let calls = a.plugins.calls()[mark..].to_vec();
    assert!(
        !calls.iter().any(|c| matches!(c, PluginCall::MarketplaceAdd { .. })),
        "the marketplace A's setup added is not added again: {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, PluginCall::Install { plugin, scope: Scope::Local, cwd }
            if plugin == "caster@caster-local" && caster_op::same_path(cwd, b.root()))),
        "B gets its own installation: {calls:?}"
    );
    let user: toml::Table = std::fs::read_to_string(&a.user_file).unwrap().parse().unwrap();
    assert!(user["projects"].get("work").is_some() && user["projects"].get("other").is_some());

    // A leaves first: B keeps the marketplace, its files and its registration.
    let mark = a.plugins.calls().len();
    a.uninstall(UninstallScope::Machine).unwrap();
    let calls = a.plugins.calls()[mark..].to_vec();
    assert!(
        !calls.iter().any(|c| matches!(c, PluginCall::MarketplaceRemove { .. })),
        "{calls:?}"
    );
    assert!(market.join(".claude-plugin").join("marketplace.json").is_file());
    let user: toml::Table = std::fs::read_to_string(&a.user_file).unwrap().parse().unwrap();
    assert!(user["projects"].get("work").is_none() && user["projects"].get("other").is_some());

    // B leaves last and takes the marketplace along, although A's setup added it.
    let mark = a.plugins.calls().len();
    let out = b.uninstall(UninstallScope::Machine).unwrap();
    assert!(out.result.is_some());
    let calls = a.plugins.calls()[mark..].to_vec();
    assert!(
        calls.contains(&PluginCall::MarketplaceRemove {
            name: LOCAL_MARKETPLACE.into()
        }),
        "{calls:?}"
    );
    assert!(!market.exists(), "the materialised marketplace is gone");
    let user: toml::Table = std::fs::read_to_string(&a.user_file).unwrap().parse().unwrap();
    assert!(user.get("projects").is_none(), "{user:?}");
}

#[test]
fn adopt_setup_records_its_files_before_a_failing_plugin_call() {
    let mut plugins = FakePlugins::new();
    plugins.error = Some(caster_contracts::CasterError::new(
        ErrorCode::ProviderUnavailable,
        "request failed: error",
    ));
    let w = adopted(plugins);
    let e = w.setup(PluginMode::Local, false).unwrap_err();
    assert_eq!(e.code, ErrorCode::ProviderUnavailable);
    let market = marketplace_dir(&w.ctx().user);
    assert!(market.join("plugin").is_dir(), "the transaction applied");
    assert!(w.user_file.is_file());

    // Uninstall still finds what setup wrote, and no plugin call is recorded as made.
    let out = w.uninstall(UninstallScope::Machine).unwrap();
    assert!(out.result.is_some());
    assert!(!market.exists());
    assert!(!w.user_file.exists());
}

/// An adopted project (rust preset) that allows `kimi`.
fn allowing_kimi() -> World {
    let w = World::with_plugins(FakePlugins::new());
    let mut input = InitInput::default();
    input.preset = PresetArg::Rust;
    input.executors = vec!["kimi".into()];
    w.init_with(&w.ctx(), input).expect("init applies");
    w
}

fn setup_executors(
    w: &World,
    names: &[&str],
) -> Result<caster_contracts::adopt::SetupOutput, caster_contracts::CasterError> {
    let mut input = SetupInput::default();
    input.plugin = PluginMode::None;
    input.executors = names.iter().map(|n| (*n).to_string()).collect();
    SetupOp::run(&w.ctx(), input).map(|o| o.0)
}

fn executor_tables(w: &World) -> Vec<toml::Table> {
    let user: toml::Table = std::fs::read_to_string(&w.user_file).unwrap().parse().unwrap();
    user.get("executors")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().map(|t| t.as_table().unwrap().clone()).collect())
        .unwrap_or_default()
}

#[test]
fn setup_adds_executor_entry_once() {
    let w = allowing_kimi();
    let first = setup_executors(&w, &["kimi"]).unwrap();
    assert!(first.result.is_some());
    let second = setup_executors(&w, &["kimi", "kimi"]).unwrap();
    assert!(second.result.is_none(), "nothing more to write");
    assert_eq!(
        plan_lines(&second.plan),
        [format!(
            "replace {} (refused)",
            w.user_file.to_string_lossy().replace('\\', "/")
        )],
        "the plan says the entry is kept"
    );
    assert!(
        second.plan.steps[0]
            .diff
            .contains("[[executors]] kimi for project work is already in the user config; kept as it is")
    );

    let tables = executor_tables(&w);
    assert_eq!(tables.len(), 1, "{tables:?}");
    let e = &tables[0];
    assert_eq!(e["name"].as_str(), Some("kimi"));
    assert_eq!(e["kind"].as_str(), Some("kimi"));
    assert_eq!(e["project"].as_str(), Some("work"));
    assert_eq!(e["cli"].as_str(), Some("kimi"));
    assert_eq!(e["quota"].as_bool(), Some(true));
    assert_eq!(e["home"].as_str(), Some("~/.kimi-work"));
    let parent = w.root().parent().unwrap();
    assert_eq!(
        e["clone"].as_str(),
        Some(parent.join("work-kimi").to_string_lossy().replace('\\', "/").as_str()),
        "the clone sits beside the main root"
    );
    assert_eq!(e.len(), 7, "nothing else is set: {e:?}");

    // An entry the owner wrote by hand (no project: it serves every project) is kept as it is.
    let w = allowing_kimi();
    std::fs::create_dir_all(w.user_file.parent().unwrap()).unwrap();
    let mine =
        "schema = 1\n\n[[executors]]\nname = \"kimi\"\nkind = \"kimi\"\nclone = \"C:/x/clone\"\nhome = \"~/.kimi-x\"\n";
    std::fs::write(&w.user_file, mine).unwrap();
    let out = setup_executors(&w, &["kimi"]).unwrap();
    assert!(out.plan.steps.iter().any(|s| s.diff.contains("kept as it is")));
    let tables = executor_tables(&w);
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0]["clone"].as_str(), Some("C:/x/clone"));
}

#[test]
fn setup_executor_needs_project_allowance() {
    // The project does not allow kimi: refused, with init's remedy, and nothing written.
    let w = adopted(FakePlugins::new());
    let e = setup_executors(&w, &["kimi"]).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert_eq!(
        e.remediation.as_ref().and_then(|r| r.command.as_deref()),
        Some("caster init --executor kimi")
    );
    assert!(!w.user_file.exists());

    // A generic name is refused even when the project allows it: its command needs a hand edit.
    let w = World::with_plugins(FakePlugins::new());
    let mut input = InitInput::default();
    input.preset = PresetArg::Rust;
    input.executors = vec!["aider".into()];
    w.init_with(&w.ctx(), input).unwrap();
    for name in ["aider", "generic"] {
        let e = setup_executors(&w, &[name]).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{name}");
        assert!(
            e.message.contains("a generic executor needs its command"),
            "{}",
            e.message
        );
    }
    assert!(!w.user_file.exists());

    // Plan mode shows the entry and writes nothing.
    let w = allowing_kimi();
    let mut r = Registry::new();
    caster_adopt::register(&mut r);
    let mut ctx = w.ctx();
    ctx.opts.plan = true;
    let rendered = r
        .run_json(&ctx, "setup", json!({"plugin": "none", "executors": ["kimi"]}))
        .unwrap();
    assert!(rendered.json["result"].is_null());
    let diff = rendered.json["plan"]["steps"][0]["diff"].as_str().unwrap();
    assert!(
        diff.contains("+[[executors]]") && diff.contains("+name = \"kimi\""),
        "{diff}"
    );
    assert!(!w.user_file.exists());
}

#[test]
fn uninstall_removes_setup_executor_entry() {
    // Setup with the executor on the owner's user config, then uninstall: the owner's text is back.
    let w = allowing_kimi();
    std::fs::create_dir_all(w.user_file.parent().unwrap()).unwrap();
    let mine = "schema = 1\n\n[quota]\nclaude = false\n";
    std::fs::write(&w.user_file, mine).unwrap();
    setup_executors(&w, &["kimi"]).unwrap();
    assert_eq!(executor_tables(&w).len(), 1);
    let out = w.uninstall(UninstallScope::Machine).unwrap();
    assert!(out.result.is_some());
    assert_eq!(std::fs::read_to_string(&w.user_file).unwrap(), mine);

    // A project set up first, then its executor in a second setup: uninstall removes both entries, and the user
    // config setup created goes whole.
    let w = allowing_kimi();
    setup_executors(&w, &[]).unwrap();
    setup_executors(&w, &["kimi"]).unwrap();
    assert_eq!(executor_tables(&w).len(), 1);
    w.uninstall(UninstallScope::Machine).unwrap();
    assert!(!w.user_file.exists());

    // An entry changed since setup is left in place, and the plan says so.
    let w = allowing_kimi();
    std::fs::create_dir_all(w.user_file.parent().unwrap()).unwrap();
    std::fs::write(&w.user_file, mine).unwrap();
    setup_executors(&w, &["kimi"]).unwrap();
    let text = std::fs::read_to_string(&w.user_file).unwrap();
    std::fs::write(&w.user_file, text.replace("cli = \"kimi\"", "cli = \"kimi-beta\"")).unwrap();
    let out = w.uninstall(UninstallScope::Machine).unwrap();
    assert!(
        out.plan.steps.iter().any(|s| s
            .diff
            .contains("[[executors]] kimi of project work changed since setup; left in place")),
        "{:?}",
        plan_lines(&out.plan)
    );
    let tables = executor_tables(&w);
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0]["cli"].as_str(), Some("kimi-beta"));
    let user: toml::Table = std::fs::read_to_string(&w.user_file).unwrap().parse().unwrap();
    assert!(user.get("projects").is_none(), "the project entry still goes");
}
