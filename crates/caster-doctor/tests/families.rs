//! One passing and one failing case per doctor family (build plan A7), each through the check as `doctor` runs it.

mod common;

use caster_contracts::adopt::CheckStatus::{Fail, Pass, Skip, Warn};
use caster_contracts::ledger::{
    ActKind, Event, OwnerAct, Provenance, Role, RoleVia, SessionRole, Source, TtyProvenance,
};
use caster_io::ledger::Ledger;
use caster_op::Op;
use caster_op::fakes::FakePlugins;
use common::*;
use std::sync::Arc;

// ----- CFG -----

#[test]
fn doctor_cfg_passes_on_a_valid_config() {
    let w = World::new(&quiet_config());
    let ctx = w.ctx();
    for id in caster_doctor::CHECK_IDS.iter().filter(|id| id.starts_with("CFG")) {
        assert_status(&w.check(&ctx, id), Pass);
    }
}

#[test]
fn doctor_cfg_reports_scope_and_unknown_keys() {
    // A machine fact in caster.toml (R-SCOPE-01) and a typo.
    let w = World::new(&config(
        "[git]\nrequire_private = false\n\n[claude]\ncli = \"claude\"\n\n[lane]\nstal_min = 5\n",
    ));
    let ctx = w.ctx();
    assert!(ctx.project.is_none(), "the scope error keeps the config from loading");
    let scope = w.check(&ctx, "CFG002");
    assert_status(&scope, Fail);
    assert!(scope.evidence.iter().any(|e| e.contains("claude")), "{scope:?}");
    assert_eq!(scope.fix.as_deref(), Some("caster config explain claude"));
    let typo = w.check(&ctx, "CFG020");
    assert_status(&typo, Warn);
    assert!(typo.evidence.iter().any(|e| e.contains("lane.stal_min")), "{typo:?}");
    assert_status(&w.check(&ctx, "CFG004"), Pass);
}

/// A valid two-specialist team (schema 2 is set by the test).
const TEAM: &str = r#"[git]
require_private = false

[specialists.head]
name = "Lead"
slices = ["CORE*"]
charter = "CORE0"
owns = ["src/core/**"]

[specialists.alpha]
name = "Ana"
slices = ["DOC*"]
charter = "DOC0"
owns = ["docs/**"]
produces = [{ path = "docs/out/*.toml", to = ["head"] }]

[specialists.alpha.classes]
guide = { sample = 0.5, paths = ["docs/guide/**"] }
"#;

#[test]
fn doctor_reports_cfg030_to_cfg035() {
    // A valid team passes every check, and is not even mentioned by the others.
    let good = config(TEAM).replacen("schema = 1", "schema = 2", 1);
    let w = World::new(&good);
    let ctx = w.ctx();
    for id in ["CFG030", "CFG031", "CFG032", "CFG033", "CFG034", "CFG035"] {
        assert_status(&w.check(&ctx, id), Pass);
    }

    // One broken thing per code.
    let broken = good
        .replace("owns = [\"docs/**\"]", "owns = [\"docs/**\", \"src/core/**\"]") // 030: owns overlap
        .replace("charter = \"DOC0\"", "charter = \"DOC1\"") // 031: not a charter
        .replace(
            "[specialists.alpha]",
            "[specialists.alpha]\nmodels = { janitor = \"x\" }",
        ) // 032: not an engine role
        .replace("sample = 0.5", "sample = 2.0") // 033: sample out of range
        .replace("name = \"Ana\"", "name = \"go\"") // 034: an act word
        .replace("to = [\"head\"]", "to = [\"ghost\"]"); // 035: unknown specialist
    let w = World::new(&broken);
    let ctx = w.ctx();
    for (id, key) in [
        ("CFG030", "specialists.alpha.owns"),
        ("CFG031", "specialists.alpha.charter"),
        ("CFG032", "specialists.alpha.models.janitor"),
        ("CFG033", "specialists.alpha.classes.guide.sample"),
        ("CFG034", "specialists.alpha.name"),
        ("CFG035", "specialists.alpha.produces[0].to"),
    ] {
        let r = w.check(&ctx, id);
        assert_status(&r, Fail);
        assert!(r.evidence.iter().any(|e| e.contains(key)), "{id}: {r:?}");
        assert_eq!(r.fix.as_deref(), Some("caster config validate"), "{id}");
    }
    // The Head missing is CFG031 too.
    let no_head = good.replace("[specialists.head]", "[specialists.chief]");
    let w = World::new(&no_head);
    let r = w.check(&w.ctx(), "CFG031");
    assert_status(&r, Fail);
    assert!(r.evidence.iter().any(|e| e.contains("Head")), "{r:?}");
}

#[test]
fn doctor_cfg_fails_outside_a_project_and_on_a_bad_grammar() {
    let dir = tempfile::tempdir().unwrap();
    let w = World::new(&quiet_config());
    let mut ctx = w.ctx();
    ctx.cwd = dir.path().to_path_buf();
    ctx.project = None;
    let r = w.check(&ctx, "CFG001");
    assert_status(&r, Fail);
    assert_eq!(r.fix.as_deref(), Some("caster init --plan"));
    assert_status(&w.check(&ctx, "CFG004"), Skip);

    let w = World::new(&config("[git]\nrequire_private = false\n\n[ids]\ntrack = \"(a|b\"\n"));
    let r = w.check(&w.ctx(), "CFG004");
    assert_status(&r, Fail);
    assert!(r.evidence.iter().any(|e| e.contains("ids.track")), "{r:?}");
}

#[test]
fn doctor_cfg_checks_the_user_config_too() {
    let w = World::new(&quiet_config());
    let ctx = w.ctx();
    // A project key in the user config.
    std::fs::write(
        ctx.user_file.as_ref().unwrap(),
        "schema = 1\n\n[gate]\nverify = \"x\"\n",
    )
    .unwrap();
    let r = w.check(&ctx, "CFG002");
    assert_status(&r, Fail);
    assert!(r.evidence.iter().any(|e| e.starts_with("user config: ")), "{r:?}");
}

// ----- GIT -----

#[test]
fn doctor_git_passes_with_the_generated_hooks() {
    let w = World::new(&quiet_config());
    w.install_hooks(VERIFY);
    let ctx = w.ctx();
    for id in ["GIT001", "GIT002", "GIT003", "GIT004", "GIT005", "GIT006"] {
        assert_status(&w.check(&ctx, id), Pass);
    }
}

#[test]
fn doctor_git_fails_without_hooks() {
    let w = World::new(&quiet_config());
    let ctx = w.ctx();
    let r = w.check(&ctx, "GIT001");
    assert_status(&r, Fail);
    assert_eq!(r.fix.as_deref(), Some("git config core.hooksPath .caster/hooks"));
    let r = w.check(&ctx, "GIT002");
    assert_status(&r, Fail);
    assert_eq!(r.fix.as_deref(), Some("caster gate install"));
    assert_status(&w.check(&ctx, "GIT003"), Skip);
}

#[test]
fn doctor_git_hooks_path_to_a_missing_dir_fails() {
    let w = World::new(&quiet_config());
    w.install_hooks(VERIFY);
    w.git(&["config", "core.hooksPath", "/c/somewhere/else/hooks"]);
    let r = w.check(&w.ctx(), "GIT001");
    assert_status(&r, Fail);
    assert!(r.message.contains("does not exist"), "{r:?}");
}

#[test]
fn doctor_git_stale_hook_fails_git003() {
    let w = World::new(&quiet_config());
    w.install_hooks("echo an older verify");
    let r = w.check(&w.ctx(), "GIT003");
    assert_status(&r, Fail);
    assert_eq!(r.fix.as_deref(), Some("caster gate install"));
}

/// GIT003 warns while `gate.verify` is still the bootstrap `caster init` writes (E5a): the hook is current, but it
/// passes every commit.
#[test]
fn doctor_git003_warns_while_the_gate_is_the_bootstrap() {
    let bootstrap = caster_core::config::BOOTSTRAP_VERIFY;
    let w = World::new(&format!(
        "schema = 1

[project]
id = \"fixture\"

[gate]
verify = '{bootstrap}'

[git]
require_private = false
"
    ));
    w.install_hooks(bootstrap);
    let r = w.check(&w.ctx(), "GIT003");
    assert_status(&r, Warn);
    assert!(r.message.contains("bootstrap"), "{r:?}");
    assert!(r.fix.as_deref().is_some_and(|f| f.contains("gate.verify")), "{r:?}");
}

#[test]
fn doctor_git004_detects_a_hook_manager() {
    let w = World::new(&quiet_config());
    w.install_hooks(VERIFY);
    w.write(".husky/pre-commit", "npx lint-staged\n");
    let ctx = w.ctx();
    assert_status(&w.check(&ctx, "GIT004"), Warn);
    // husky took core.hooksPath over.
    std::fs::create_dir_all(w.root().join(".husky/_")).unwrap();
    w.git(&["config", "core.hooksPath", ".husky/_"]);
    let r = w.check(&ctx, "GIT004");
    assert_status(&r, Fail);
    assert!(r.evidence.iter().any(|e| e.contains(".husky/_")), "{r:?}");
}

#[test]
fn doctor_git005_needs_the_lfs_delegates() {
    let w = World::new(&quiet_config());
    w.install_hooks(VERIFY);
    w.write(".gitattributes", "*.psd filter=lfs diff=lfs merge=lfs -text\n");
    let ctx = w.ctx();
    let r = w.check(&ctx, "GIT005");
    assert_status(&r, Fail);
    assert!(r.evidence.iter().any(|e| e.starts_with("post-checkout")), "{r:?}");
    let hooks = w.root().join(".caster/hooks");
    for hook in ["pre-push", "post-checkout", "post-commit", "post-merge"] {
        std::fs::write(hooks.join(hook), format!("#!/bin/sh\ngit lfs {hook} \"$@\"\n")).unwrap();
    }
    assert_status(&w.check(&ctx, "GIT005"), Pass);
}

#[test]
fn doctor_git006_follows_require_private() {
    // verify, with a remote no forge check covers (the fixture's local bare origin).
    let w = World::new(&config(""));
    let r = w.check(&w.ctx(), "GIT006");
    assert_status(&r, Fail);
    assert!(r.message.contains("no built-in check"), "{r:?}");

    // verify, on GitHub, with no gh on PATH.
    w.git(&["remote", "set-url", "origin", "https://github.com/acme/api.git"]);
    let empty = tempfile::tempdir().unwrap();
    let path = empty.path().display().to_string();
    let r = w.check(&w.ctx_with(&[("PATH", &path)]), "GIT006");
    assert_status(&r, Fail);
    assert!(r.message.contains("gh"), "{r:?}");

    // attest: refused until the owner attests the exact URL.
    let w = World::new(&config("[git]\nrequire_private = \"attest\"\n"));
    let ctx = w.ctx();
    assert_status(&w.check(&ctx, "GIT006"), Warn);
    let url = w.git(&["remote", "get-url", "--push", "origin"]);
    let mut act = OwnerAct::default();
    act.act = ActKind::AttestPrivate;
    act.remote_url = Some(url);
    let mut tty = TtyProvenance::default();
    tty.user = "owner".into();
    act.provenance = Some(Provenance::Tty(tty));
    Ledger::open(&w.ops)
        .unwrap()
        .append_at(
            caster_op::fakes::epoch(),
            Event::OwnerAct(act),
            Source::cli("attest-private", Role::Owner),
        )
        .unwrap();
    assert_status(&w.check(&ctx, "GIT006"), Pass);
}

// ----- PLG -----

#[test]
fn doctor_plg_passes_with_a_matching_plugin() {
    let w = World::new(&quiet_config());
    let mut ctx = w.ctx();
    ctx.providers.plugins = plugins(Some(plugin_info(version(), true)));
    assert_status(&w.check(&ctx, "PLG001"), Pass);
    assert_status(&w.check(&ctx, "PLG002"), Pass);
}

#[test]
fn doctor_plg_reports_a_missing_or_stale_plugin() {
    let w = World::new(&quiet_config());
    let mut ctx = w.ctx();
    ctx.providers.plugins = plugins(None);
    let r = w.check(&ctx, "PLG001");
    assert_status(&r, Warn);
    assert_eq!(r.fix.as_deref(), Some("caster setup --yes"));
    assert_status(&w.check(&ctx, "PLG002"), Skip);

    let mut ctx = w.ctx();
    ctx.providers.plugins = plugins(Some(plugin_info("0.0.1+deadbeef", true)));
    let r = w.check(&ctx, "PLG002");
    assert_status(&r, Fail);
    assert!(r.message.contains("0.0.1"), "{r:?}");

    // The installed copy is not the one setup materialised.
    w.materialise_plugin(&format!("{}+aaaaaaaa", version()), "caster");
    let mut ctx = w.ctx();
    ctx.providers.plugins = plugins(Some(plugin_info(&format!("{}+bbbbbbbb", version()), true)));
    assert_status(&w.check(&ctx, "PLG002"), Fail);

    // Same version, another plugin tree than the one this binary embeds: setup was not re-run.
    let mut ctx0 = caster_op::fakes::ctx(std::path::Path::new("."));
    ctx0.plugin_tree = Some(common::PLUGIN_TREE.to_string());
    let tree = caster_doctor::VersionOp::run(&ctx0, Default::default())
        .unwrap()
        .plugin_tree
        .clone()
        .expect("the context carries a plugin tree");
    assert_eq!(tree, common::PLUGIN_TREE);
    let other = if tree == "00000000" { "11111111" } else { "00000000" };
    let mut ctx = w.ctx();
    ctx.providers.plugins = plugins(Some(plugin_info(&format!("{}+{other}", version()), true)));
    let r = w.check(&ctx, "PLG002");
    assert_status(&r, Fail);
    assert!(r.message.contains("tree hash"), "{r:?}");
    assert!(
        r.evidence.iter().any(|e| e == &format!("binary plugin tree {tree}")),
        "{r:?}"
    );
    let mut ctx = w.ctx();
    let current = format!("{}+{tree}", version());
    w.materialise_plugin(&current, "caster");
    ctx.providers.plugins = plugins(Some(plugin_info(&current, true)));
    assert_status(&w.check(&ctx, "PLG002"), Pass);

    // Disabled, and not readable in a sandbox.
    let mut ctx = w.ctx();
    ctx.providers.plugins = plugins(Some(plugin_info(version(), false)));
    assert_status(&w.check(&ctx, "PLG001"), Warn);
    ctx.caps.read_claude_data = false;
    assert_status(&w.check(&ctx, "PLG001"), Skip);
}

// ----- MCP and HK -----

#[test]
fn doctor_mcp_and_hk_pass_when_the_command_resolves() {
    let w = World::new(&quiet_config());
    let exe = w.repo.scratch().join("bin").join(exe_name("caster"));
    fake_exe(&exe);
    w.materialise_plugin(version(), &exe.display().to_string());
    let ctx = w.ctx();
    assert_status(&w.check(&ctx, "MCP001"), Pass);
    assert_status(&w.check(&ctx, "HK001"), Pass);
}

#[test]
fn doctor_mcp_and_hk_fail_when_the_command_is_gone() {
    let w = World::new(&quiet_config());
    let gone = w.repo.scratch().join("gone").join(exe_name("caster"));
    w.materialise_plugin(version(), &gone.display().to_string());
    let ctx = w.ctx();
    let r = w.check(&ctx, "MCP001");
    assert_status(&r, Fail);
    assert_eq!(r.fix.as_deref(), Some("caster setup --yes"));
    assert_status(&w.check(&ctx, "HK001"), Fail);
}

#[test]
fn doctor_mcp_without_a_local_plugin_checks_the_bare_command_on_path() {
    let w = World::new(&quiet_config());
    let bin = w.repo.scratch().join("pathbin");
    let mut ctx = w.ctx_with(&[("PATH", &bin.display().to_string())]);
    ctx.providers.plugins = plugins(Some(plugin_info(version(), true)));
    assert_status(&w.check(&ctx, "MCP001"), Fail);
    fake_exe(&bin.join(exe_name("caster")));
    assert_status(&w.check(&ctx, "MCP001"), Pass);
    // Not installed at all: nothing to check.
    let ctx2 = {
        let mut c = w.ctx();
        c.providers.plugins = plugins(None);
        c
    };
    assert_status(&w.check(&ctx2, "HK001"), Skip);
}

// ----- AGT -----

#[test]
fn doctor_agt_passes_on_a_valid_plugin() {
    let w = World::new(&quiet_config());
    w.materialise_plugin(version(), "caster");
    let ctx = w.ctx();
    assert_status(&w.check(&ctx, "AGT001"), Pass);
    assert_status(&w.check(&ctx, "AGT002"), Pass);
    assert_status(&w.check(&ctx, "AGT003"), Pass);
}

#[test]
fn doctor_agt_fails_on_invalid_agents_and_vendored_binaries() {
    let w = World::new(&quiet_config());
    let plugin = w.materialise_plugin(version(), "caster");
    std::fs::remove_file(plugin.join("agents").join("reviewer.md")).unwrap();
    std::fs::write(plugin.join("agents").join("digest.md"), "---\nname: other\n---\nbody\n").unwrap();
    let mut ctx = w.ctx();
    let mut fake = FakePlugins::new();
    fake.findings = vec!["agents/digest.md: name does not match".into()];
    ctx.providers.plugins = Arc::new(fake);
    assert_status(&w.check(&ctx, "AGT001"), Fail);
    let r = w.check(&ctx, "AGT002");
    assert_status(&r, Fail);
    assert!(r.evidence.iter().any(|e| e == "reviewer: missing"), "{r:?}");
    assert!(
        r.evidence.iter().any(|e| e.starts_with("digest: frontmatter name")),
        "{r:?}"
    );

    std::fs::create_dir_all(w.root().join(".caster/bin")).unwrap();
    std::fs::write(w.root().join(".caster/bin/tool.exe"), b"MZ\x90\x00\x03\x00").unwrap();
    // A whole checkout under .claude/worktrees/ is not looked into.
    std::fs::create_dir_all(w.root().join(".claude/worktrees/x/bin")).unwrap();
    std::fs::write(w.root().join(".claude/worktrees/x/bin/app"), b"\x7fELF\x02").unwrap();
    let r = w.check(&ctx, "AGT003");
    assert_status(&r, Fail);
    assert_eq!(r.evidence, vec![".caster/bin/tool.exe".to_string()]);
}

// ----- WT -----

#[test]
fn doctor_wt_passes_with_no_extra_worktrees() {
    let w = World::new(&quiet_config());
    let ctx = w.ctx();
    assert_status(&w.check(&ctx, "WT001"), Pass);
    assert_status(&w.check(&ctx, "WT002"), Pass);
}

#[test]
fn doctor_wt_reports_stale_and_finished_worktrees() {
    let w = World::new(&quiet_config());
    let gone = w.repo.scratch().join("gone-wt");
    let gone_s = gone.display().to_string();
    w.git(&["worktree", "add", "-q", "-b", "scratch", &gone_s]);
    std::fs::remove_dir_all(&gone).unwrap();
    let lane = w.repo.scratch().join("lane-wt");
    let lane_s = lane.display().to_string();
    w.git(&["worktree", "add", "-q", "-b", "worktree-agent-abc123", &lane_s]);
    let ctx = w.ctx();
    let r = w.check(&ctx, "WT001");
    assert_status(&r, Warn);
    assert_eq!(r.fix.as_deref(), Some("git worktree prune"));
    // A fresh lane is not reported; one created two days ago with nothing to merge is.
    assert_status(&w.check(&ctx, "WT002"), Pass);
    let two_days = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 24 * 3600);
    std::fs::File::options()
        .write(true)
        .open(lane.join(".git"))
        .unwrap()
        .set_modified(two_days)
        .unwrap();
    let r = w.check(&ctx, "WT002");
    assert_status(&r, Warn);
    assert!(r.evidence.iter().any(|e| e.contains("worktree-agent-abc123")), "{r:?}");
    assert_eq!(r.fix.as_deref(), Some("caster lane clean --merged --plan"));
}

// ----- WIN -----

#[test]
fn doctor_win_checks_path_length_and_long_paths() {
    let mut w = World::new(&quiet_config());
    w.machine.windows = Some(true);
    let ctx = w.ctx();
    let short_enough = ctx.project.as_ref().unwrap().main_root.as_os_str().len() <= 80;
    let r = w.check(&ctx, "WIN001");
    assert_status(&r, if short_enough { Pass } else { Warn });
    assert_status(&w.check(&ctx, "WIN002"), Warn);
    w.git(&["config", "core.longpaths", "true"]);
    assert_status(&w.check(&ctx, "WIN002"), Pass);

    // A main root over 80 characters.
    let long = w.repo.scratch().join("a".repeat(40)).join("b".repeat(40));
    std::fs::create_dir_all(&long).unwrap();
    let mut ctx = w.ctx();
    if let Some(p) = ctx.project.as_mut() {
        p.main_root = long.clone();
    }
    let r = w.check(&ctx, "WIN001");
    assert_status(&r, Warn);

    // Elsewhere the WIN checks do not apply.
    w.machine.windows = Some(false);
    let ctx = w.ctx();
    assert_status(&w.check(&ctx, "WIN001"), Skip);
    assert_status(&w.check(&ctx, "WIN002"), Skip);
}

// ----- DEC -----

#[test]
fn doctor_dec_passes_on_appends_only() {
    let w = World::new(&quiet_config());
    let path = "docs/process/DECISIONS.md";
    w.write(path, "# Decisions\n\n## 2026-01-01 — Q1 One\nDecision: a.\n");
    w.git(&["add", "--", path]);
    w.repo
        .git(&["commit", "-q", "--no-verify", "-m", "Owner 2026-01-01: decision 1"]);
    w.write(
        path,
        "# Decisions\n\n## 2026-01-01 — Q1 One\nDecision: a.\n\n## 2026-01-02 — Q2 Two\nDecision: b.\n",
    );
    w.git(&["add", "--", path]);
    w.repo
        .git(&["commit", "-q", "--no-verify", "-m", "Owner 2026-01-02: decision 2"]);
    assert_status(&w.check(&w.ctx(), "DEC001"), Pass);
}

#[test]
fn doctor_dec_fails_on_a_rewrite() {
    let w = World::new(&quiet_config());
    let path = "docs/process/DECISIONS.md";
    w.write(path, "# Decisions\n\n## 2026-01-01 — Q1 One\nDecision: a.\n");
    w.git(&["add", "--", path]);
    w.repo
        .git(&["commit", "-q", "--no-verify", "-m", "Owner 2026-01-01: decision 1"]);
    w.write(path, "# Decisions\n\n## 2026-01-01 — Q1 One\nDecision: b, after all.\n");
    w.git(&["add", "--", path]);
    w.repo.git(&[
        "commit",
        "-q",
        "--no-verify",
        "-m",
        "Owner 2026-01-02: quietly change it",
    ]);
    let r = w.check(&w.ctx(), "DEC001");
    assert_status(&r, Fail);
    assert!(r.evidence.iter().any(|e| e.contains("quietly change it")), "{r:?}");
}

// ----- CTX -----

#[test]
fn doctor_ctx_passes_with_small_memory_and_the_guard_on() {
    let w = World::new(&quiet_config());
    w.write("CLAUDE.md", "@AGENTS.md\n\nShort pointer.\n");
    w.write("AGENTS.md", "# Agents\n\nRules.\n");
    let ctx = w.ctx();
    let r = w.check(&ctx, "CTX001");
    assert_status(&r, Pass);
    assert_status(&w.check(&ctx, "CTX002"), Pass);
}

#[test]
fn doctor_ctx_warns_on_large_memory_and_the_guard_off() {
    let w = World::new(&config(
        "[git]\nrequire_private = false\n\n[orchestrator]\ncontext_guard = \"off\"\n",
    ));
    w.write("CLAUDE.md", "@AGENTS.md\n");
    w.write("AGENTS.md", &"x".repeat(41_000));
    let ctx = w.ctx();
    let r = w.check(&ctx, "CTX001");
    assert_status(&r, Warn);
    assert!(r.evidence.iter().any(|e| e.starts_with("AGENTS.md: 41000")), "{r:?}");
    assert_status(&w.check(&ctx, "CTX002"), Warn);
}

// ----- RUL -----

#[test]
fn doctor_rul_passes_when_every_mechanism_is_active() {
    let w = World::new(&quiet_config());
    w.install_hooks(VERIFY);
    let mut ctx = w.ctx();
    ctx.providers.plugins = plugins(Some(plugin_info(version(), true)));
    assert_status(&w.check(&ctx, "RUL001"), Pass);
}

#[test]
fn doctor_rul_lists_rules_without_their_mechanism() {
    let w = World::new(&quiet_config());
    let mut ctx = w.ctx();
    ctx.providers.plugins = plugins(None);
    let r = w.check(&ctx, "RUL001");
    assert_status(&r, Warn);
    assert!(r.evidence.iter().any(|e| e.contains("R-GIT-04 (soft)")), "{r:?}");
    assert!(
        r.evidence
            .iter()
            .any(|e| e.starts_with("git hooks are missing") && e.contains("R-GATE-01 (hard)")),
        "{r:?}"
    );
    assert_eq!(r.fix.as_deref(), Some("caster setup --yes && caster gate install"));
}

fn owner_act(act: ActKind, provenance: Option<Provenance>) -> Event {
    let mut a = OwnerAct::default();
    a.act = act;
    a.provenance = provenance;
    Event::OwnerAct(a)
}

fn tty() -> Option<Provenance> {
    let mut t = TtyProvenance::default();
    t.user = "owner".into();
    Some(Provenance::Tty(t))
}

#[test]
fn doctor_rul002_lists_owner_acts_with_their_provenance() {
    let w = World::new(&quiet_config());
    let ctx = w.ctx();
    let r = w.check(&ctx, "RUL002");
    assert_status(&r, Pass);
    assert!(r.message.starts_with("no owner act"), "{r:?}");

    let ledger = Ledger::open(&w.ops).unwrap();
    let at = caster_op::fakes::epoch();
    ledger
        .append_at(at, owner_act(ActKind::Hold, tty()), Source::cli("hold", Role::Owner))
        .unwrap();
    let mut reg = SessionRole::default();
    reg.session_id = "0123456789abcdef".into();
    reg.role = Role::Orchestrator;
    reg.via = RoleVia::UpToken;
    ledger
        .append_at(
            at,
            Event::SessionRole(reg),
            Source::hook("user-prompt", "0123456789abcdef", None),
        )
        .unwrap();
    let r = w.check(&ctx, "RUL002");
    assert_status(&r, Pass);
    assert!(r.message.starts_with("1 owner act(s)"), "{r:?}");
    assert!(r.evidence.iter().any(|e| e.ends_with("hold at a terminal")), "{r:?}");
    assert!(
        r.evidence
            .iter()
            .any(|e| e.ends_with("session 01234567 became the orchestrator by the up token")),
        "{r:?}"
    );
}

#[test]
fn doctor_rul002_warns_on_an_owner_act_without_provenance() {
    let w = World::new(&quiet_config());
    let ledger = Ledger::open(&w.ops).unwrap();
    ledger
        .append_at(
            caster_op::fakes::epoch(),
            owner_act(ActKind::Go, None),
            Source::hook("pre-tool-use", "s1", Some("agent-1")),
        )
        .unwrap();
    let r = w.check(&w.ctx(), "RUL002");
    assert_status(&r, Warn);
    assert!(
        r.evidence.iter().any(|e| e.ends_with("go WITHOUT provenance: ignored")),
        "{r:?}"
    );
    assert_eq!(r.fix.as_deref(), Some("caster owner state"));
}

// ----- FCT -----

#[test]
fn doctor_fct_lists_each_unverified_fact_with_its_fallback() {
    let w = World::new(&quiet_config());
    let r = w.check(&w.ctx(), "FCT001");
    if r.evidence.is_empty() {
        assert_status(&r, Pass);
    } else {
        assert_status(&r, Warn);
        assert!(r.evidence.iter().all(|e| e.contains("fallback active")), "{r:?}");
    }
}

// ----- BIN -----

#[test]
fn doctor_bin_passes_when_this_caster_is_first_on_path() {
    let w = World::new(&quiet_config());
    let mine = w.machine.exe.clone().unwrap();
    fake_exe(&mine);
    let other = w.repo.scratch().join("other").join(exe_name("caster"));
    fake_exe(&other);
    let path = std::env::join_paths([mine.parent().unwrap(), other.parent().unwrap()]).unwrap();
    let ctx = w.ctx_with(&[("PATH", &path.to_string_lossy())]);
    assert_status(&w.check(&ctx, "BIN001"), Pass);
}

#[test]
fn doctor_bin_warns_on_a_shadowing_caster() {
    let w = World::new(&quiet_config());
    let mine = w.machine.exe.clone().unwrap();
    fake_exe(&mine);
    let other = w.repo.scratch().join("other").join(exe_name("caster"));
    fake_exe(&other);
    let path = std::env::join_paths([other.parent().unwrap(), mine.parent().unwrap()]).unwrap();
    let ctx = w.ctx_with(&[("PATH", &path.to_string_lossy())]);
    let r = w.check(&ctx, "BIN001");
    assert_status(&r, Warn);
    assert!(r.message.contains("unrelated program"), "{r:?}");
    assert!(r.evidence.iter().any(|e| e.starts_with("PATH #2")), "{r:?}");
    // Not on PATH at all.
    let ctx = w.ctx();
    assert_status(&w.check(&ctx, "BIN001"), Warn);
}
