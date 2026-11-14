//! `caster uninstall --scope project` and `caster rollback`: what init added goes, exactly (architecture §16).

mod common;

use caster_adopt::{InitOp, RollbackOp, UninstallOp};
use caster_contracts::ErrorCode;
use caster_contracts::adopt::TxnState;
use caster_contracts::input::{InitInput, PresetArg, RollbackInput, UninstallInput, UninstallScope};
use caster_op::Op;
use common::{World, plan_lines, snapshot_files, tree};
use std::path::PathBuf;

/// The fixture project's records dir.
fn adopt_dir(w: &World) -> PathBuf {
    w.ops_root.join("work").join("adopt")
}

/// Puts an applied project uninstall back into the state a cut right after its transaction leaves: its records
/// still in place, its git config keys still set, its note still pending.
fn cut_after_txn(w: &World, txn: &str) {
    let adopt = adopt_dir(w);
    let stash = adopt.join("uninstalled").join(txn);
    for e in std::fs::read_dir(&stash).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if name.starts_with("init-") {
            std::fs::rename(&p, adopt.join(&name)).unwrap();
        }
    }
    let note = stash.join("unset.json");
    let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&note).unwrap()).unwrap();
    assert!(!v["records"].as_array().unwrap().is_empty(), "{v}");
    for k in v["keys"].as_array().unwrap() {
        w.git(&["config", k["key"].as_str().unwrap(), k["value"].as_str().unwrap()])
            .unwrap();
    }
    v["pending"] = true.into();
    std::fs::write(&note, serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

#[test]
fn adopt_uninstall_cut_short_is_finished_by_the_next_run() {
    let w = World::new();
    w.init(PresetArg::Rust);
    let un = w.uninstall(UninstallScope::Project).unwrap();
    let id = un.result.as_ref().unwrap().id.clone();
    let note: serde_json::Value =
        serde_json::from_slice(&std::fs::read(adopt_dir(&w).join("uninstalled").join(&id).join("unset.json")).unwrap())
            .unwrap();
    assert_eq!(note["pending"], false, "a finished uninstall leaves a finished note");
    cut_after_txn(&w, &id);
    assert_eq!(w.config("core.hooksPath").as_deref(), Some(".caster/hooks"));

    // `--plan` shows the key the cut uninstall still has to unset, and writes nothing.
    let mut ctx = w.ctx();
    ctx.opts.plan = true;
    let mut input = UninstallInput::default();
    input.scope = UninstallScope::Project;
    let shown = UninstallOp::run(&ctx, input).unwrap().0;
    let lines = plan_lines(&shown.plan);
    assert_eq!(
        lines
            .iter()
            .filter(|l| *l == "git_config .git/config core.hooksPath")
            .count(),
        1,
        "shown once: {lines:?}"
    );
    assert!(shown.result.is_none());
    assert_eq!(w.config("core.hooksPath").as_deref(), Some(".caster/hooks"));

    // `init --plan` refuses while it is cut short: its plan would start from the stale key.
    let mut input = InitInput::default();
    input.preset = PresetArg::Rust;
    let err = InitOp::run(&ctx, input).unwrap_err();
    assert_eq!(err.code, ErrorCode::TxnConflict);
    assert!(err.message.contains(&id), "{}", err.message);

    // The next uninstall finishes it: the key goes, the records move, and nothing else is left to remove.
    let done = w.uninstall(UninstallScope::Project).unwrap();
    assert_eq!(w.config("core.hooksPath"), None);
    assert_eq!(done.result.as_ref().map(|r| r.id.as_str()), Some(id.as_str()));
    assert!(
        std::fs::read_dir(adopt_dir(&w))
            .unwrap()
            .filter_map(Result::ok)
            .all(|e| !e.file_name().to_string_lossy().starts_with("init-")),
        "the consumed records are stashed"
    );
    let again = w.uninstall(UninstallScope::Project).unwrap();
    assert!(again.plan.steps.is_empty(), "{:?}", plan_lines(&again.plan));
    assert!(again.result.is_none());

    // Its rollback still restores everything, the key included.
    w.rollback(&id).unwrap();
    assert_eq!(w.config("core.hooksPath").as_deref(), Some(".caster/hooks"));
    assert!(w.read("caster.toml").is_some());

    // A note whose transaction never applied changed nothing else: it is dropped, and the key stays.
    let stale = adopt_dir(&w).join("uninstalled").join("20990101-000000000-never");
    std::fs::create_dir_all(&stale).unwrap();
    let file = w.root().join(".git").join("config").to_string_lossy().into_owned();
    let never = serde_json::json!({
        "pending": true,
        "keys": [{ "file": file, "key": "core.hooksPath", "value": ".caster/hooks" }],
        "records": [],
    });
    std::fs::write(stale.join("unset.json"), never.to_string()).unwrap();
    let mut input = InitInput::default();
    input.preset = PresetArg::Rust;
    InitOp::run(&w.ctx_no_yes(), input).expect("a note that never applied does not block init");
    let mut input = UninstallInput::default();
    input.scope = UninstallScope::Project;
    UninstallOp::run(&w.ctx_no_yes(), input).unwrap();
    assert!(!stale.exists(), "the note is dropped");
    assert_eq!(w.config("core.hooksPath").as_deref(), Some(".caster/hooks"));
}

#[test]
fn adopt_init_finishes_a_cut_uninstall_first() {
    // An init after a cut uninstall must not leave its own core.hooksPath to the cut uninstall's pending unset.
    let w = World::new();
    w.init(PresetArg::Rust);
    let un = w.uninstall(UninstallScope::Project).unwrap();
    let id = un.result.as_ref().unwrap().id.clone();
    cut_after_txn(&w, &id);

    let out = w.init(PresetArg::Rust);
    assert!(out.result.is_some());
    assert_eq!(w.config("core.hooksPath").as_deref(), Some(".caster/hooks"));
    assert!(
        plan_lines(&out.plan).contains(&"git_config .git/config core.hooksPath".to_string()),
        "init sets the key again, recorded as its own: {:?}",
        plan_lines(&out.plan)
    );

    // So a later uninstall still removes it.
    let again = w.uninstall(UninstallScope::Project).unwrap();
    assert!(again.result.is_some());
    assert_eq!(w.config("core.hooksPath"), None);
    assert!(w.read("caster.toml").is_none());
}

/// A settings file as an owner wrote it: two-space indentation, its own entries.
const SETTINGS: &str = "{\n  \"model\": \"opus\",\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\"\n    ],\n    \"deny\": [\n      \"Bash(rm -rf /)\"\n    ]\n  }\n}\n";

#[test]
fn settings_json_merge_roundtrip() {
    // An existing settings file: init merges by key, uninstall leaves it byte-identical.
    let w = World::new();
    w.write(".claude/settings.json", SETTINGS);
    let out = w.init(PresetArg::Rust);
    assert!(plan_lines(&out.plan).contains(&"json_merge .claude/settings.json".to_string()));
    let merged = w.read(".claude/settings.json").unwrap();
    assert_ne!(merged, SETTINGS);
    let v: serde_json::Value = serde_json::from_str(&merged).unwrap();
    let deny: Vec<&str> = v["permissions"]["deny"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert_eq!(deny[0], "Bash(rm -rf /)", "the owner's entries stay first");
    assert!(deny.contains(&"Bash(git push *)"));
    assert_eq!(v["model"], "opus");
    assert_eq!(v["permissions"]["allow"][0], "Bash(ls)");
    let journal_edits = &out.result.as_ref().unwrap().json_edits;
    assert!(!journal_edits.is_empty(), "every addition is journaled as a JsonEdit");

    let un = w.uninstall(UninstallScope::Project).unwrap();
    assert!(un.result.is_some());
    assert_eq!(
        w.read(".claude/settings.json").as_deref(),
        Some(SETTINGS),
        "byte-identical"
    );

    // An entry the owner added since stays; an entry init added that the owner changed is not touched.
    let w = World::new();
    w.write(".claude/settings.json", SETTINGS);
    w.init(PresetArg::Rust);
    let mut v: serde_json::Value = serde_json::from_str(&w.read(".claude/settings.json").unwrap()).unwrap();
    v["permissions"]["deny"]
        .as_array_mut()
        .unwrap()
        .push("Bash(curl *)".into());
    let text = serde_json::to_string_pretty(&v).unwrap() + "\n";
    w.write(".claude/settings.json", &text);
    w.uninstall(UninstallScope::Project).unwrap();
    let after: serde_json::Value = serde_json::from_str(&w.read(".claude/settings.json").unwrap()).unwrap();
    let deny: Vec<&str> = after["permissions"]["deny"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x.as_str())
        .collect();
    assert_eq!(deny, ["Bash(rm -rf /)", "Bash(curl *)"]);

    // No settings file before: init creates it, uninstall removes it again.
    let w = World::new();
    w.init(PresetArg::Rust);
    assert!(w.read(".claude/settings.json").is_some());
    w.uninstall(UninstallScope::Project).unwrap();
    assert!(w.read(".claude/settings.json").is_none());
    assert!(
        !w.root().join(".claude").exists(),
        "the directory init created goes too"
    );

    // A file with comments is refused: left untouched, and the plan lists the entries to add by hand.
    let w = World::new();
    let commented = "{\n  // my settings\n  \"model\": \"opus\"\n}\n";
    w.write(".claude/settings.json", commented);
    let out = w.init(PresetArg::Rust);
    let step = out
        .plan
        .steps
        .iter()
        .find(|s| s.path == ".claude/settings.json")
        .expect("the settings step is shown");
    assert!(step.diff.starts_with("refused: "), "{}", step.diff);
    assert!(step.diff.contains("comments"));
    assert!(step.diff.contains("Bash(git push *)"), "the entries to add by hand");
    assert!(out.result.is_some(), "the rest of init applies");
    assert_eq!(w.read(".claude/settings.json").as_deref(), Some(commented));
    w.uninstall(UninstallScope::Project).unwrap();
    assert_eq!(w.read(".claude/settings.json").as_deref(), Some(commented));
}

#[test]
fn adopt_uninstall_removes_exactly_what_init_added() {
    let w = World::new();
    let agents = "# Mine\n\nKeep this.\n";
    w.write("AGENTS.md", agents);
    w.write(".gitignore", "target/\n");
    let before = snapshot_files(w.root());
    let out = w.init(PresetArg::Rust);
    assert!(out.result.is_some());
    // The project moves on: a STATUS line, an owner edit to the methodology.
    let status = w.read("docs/process/STATUS.md").unwrap() + "- 2026-11-01 G1-S1 merged (agent 1234567): x.\n";
    w.write("docs/process/STATUS.md", &status);

    let un = w.uninstall(UninstallScope::Project).unwrap();
    let lines = plan_lines(&un.plan);
    assert!(
        lines.contains(&"delete docs/process/STATUS.md (refused)".to_string()),
        "{lines:?}"
    );
    assert!(un.result.is_some());
    assert_eq!(w.read("AGENTS.md").as_deref(), Some(agents), "only the blocks went");
    assert_eq!(w.read(".gitignore").as_deref(), Some("target/\n"));
    assert_eq!(
        w.read("docs/process/STATUS.md").as_deref(),
        Some(status.as_str()),
        "history stays"
    );
    assert_eq!(w.config("core.hooksPath"), None, "unset again");
    let mut left = tree(w.root());
    left.retain(|f| !before.contains_key(f));
    assert_eq!(left, ["docs/process/STATUS.md"], "everything else init added is gone");

    // Nothing is left to remove the second time.
    let again = w.uninstall(UninstallScope::Project).unwrap();
    assert!(again.plan.steps.is_empty());
    assert!(again.result.is_none());

    // The uninstall is itself a transaction: rolling it back restores what it removed.
    let id = un.result.as_ref().unwrap().id.clone();
    w.rollback(&id).unwrap();
    assert_eq!(
        w.config("core.hooksPath").as_deref(),
        Some(".caster/hooks"),
        "the key uninstall unset is set again"
    );
    assert!(w.read("caster.toml").is_some());
    assert!(w.read(".caster/hooks/pre-commit").is_some());

    // The records came back with it: a second uninstall removes everything again.
    let again = w.uninstall(UninstallScope::Project).unwrap();
    assert!(again.result.is_some());
    assert_eq!(w.config("core.hooksPath"), None);
    assert!(w.read("caster.toml").is_none());
}

#[test]
fn adopt_rollback_restores_files_and_git_config() {
    let w = World::new();
    w.write("AGENTS.md", "# Mine\n");
    w.write(".claude/settings.json", SETTINGS);
    w.git(&["config", "core.hooksPath", "elsewhere"]).unwrap();
    let before = snapshot_files(w.root());
    let out = w.init(PresetArg::Rust);
    let id = out.result.as_ref().unwrap().id.clone();
    assert_eq!(w.config("core.hooksPath").as_deref(), Some(".caster/hooks"));
    assert_ne!(snapshot_files(w.root()), before);

    // Listed, newest first, with its state.
    let mut list = RollbackInput::default();
    list.list = true;
    let listed = RollbackOp::run(&w.ctx(), list.clone()).unwrap().0;
    assert_eq!(listed.transactions.len(), 1);
    assert_eq!(listed.transactions[0].id, id);
    assert_eq!(listed.transactions[0].label, "init");
    assert_eq!(listed.transactions[0].state, TxnState::Applied);

    // Without --yes and no terminal, nothing is restored.
    let mut input = RollbackInput::default();
    input.txn = Some(id.clone());
    let shown = RollbackOp::run(&w.ctx_no_yes(), input).unwrap().0;
    assert!(shown.result.is_none());
    assert_eq!(w.config("core.hooksPath").as_deref(), Some(".caster/hooks"));

    let rolled = w.rollback(&id).unwrap();
    let result = rolled.result.unwrap();
    assert!(result.rolled_back);
    assert_eq!(
        snapshot_files(w.root()),
        before,
        "byte-identical files, created ones gone"
    );
    assert_eq!(
        w.config("core.hooksPath").as_deref(),
        Some("elsewhere"),
        "git config restored"
    );
    assert!(!w.root().join(".caster").exists());
    assert!(!w.root().join("docs").exists());
    let listed = RollbackOp::run(&w.ctx(), list).unwrap().0;
    assert_eq!(listed.transactions[0].state, TxnState::RolledBack);

    // Its record went with it: uninstall finds nothing to remove.
    w.write(
        "caster.toml",
        "schema = 1\n[project]\nid = \"work\"\n[gate]\nverify = \"true\"\n",
    );
    let un = w.uninstall(UninstallScope::Project).unwrap();
    assert!(un.plan.steps.is_empty());

    // A second rollback, or an unknown ID, is refused.
    assert_eq!(w.rollback(&id).unwrap_err().code, ErrorCode::TxnConflict);
    assert_eq!(w.rollback("nope").unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(w.rollback("../x").unwrap_err().code, ErrorCode::NotFound);
}
