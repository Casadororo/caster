use super::*;
use std::process::Command;

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap()
}

/// A project with a file to replace, a settings file, a Markdown file with user content and a file to delete.
struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    journal: PathBuf,
}

const SETTINGS: &str = "{\n  \"permissions\": {\n    \"deny\": []\n  }\n}\n";
const AGENTS: &str = "# Project\n\nOwn text.\n";

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("proj");
        fs::create_dir_all(root.join(".claude")).unwrap();
        fs::write(root.join("a.txt"), "old\n").unwrap();
        fs::write(root.join(".claude").join("settings.json"), SETTINGS).unwrap();
        fs::write(root.join("AGENTS.md"), AGENTS).unwrap();
        fs::write(root.join("gone.txt"), "bye\n").unwrap();
        let journal = tmp.path().join("ops").join("txn");
        Self {
            _tmp: tmp,
            root,
            journal,
        }
    }

    fn p(&self, rel: &str) -> PathBuf {
        rel.split('/').fold(self.root.clone(), |p, s| p.join(s))
    }

    fn txn(&self) -> Txn {
        let mut t = Txn::begin(&self.journal, "init").unwrap();
        t.write(&self.p("a.txt"), b"new\n".to_vec(), WriteMode::Replace)
            .write(&self.p("deep/dir/b.txt"), b"created\n".to_vec(), WriteMode::Create)
            .write(
                &self.p(".claude/settings.json"),
                br#"{"permissions": {"deny": ["Bash(git push *)"]}, "env": {"X": "1"}}"#.to_vec(),
                WriteMode::JsonMerge,
            )
            .write(
                &self.p("AGENTS.md"),
                managed_block("", "rules", "<!--", "- rule one").into_bytes(),
                WriteMode::Merge,
            )
            .delete(&self.p("gone.txt"));
        t
    }

    fn originals_intact(&self) {
        assert_eq!(read(&self.p("a.txt")), "old\n");
        assert_eq!(read(&self.p(".claude/settings.json")), SETTINGS);
        assert_eq!(read(&self.p("AGENTS.md")), AGENTS);
        assert_eq!(read(&self.p("gone.txt")), "bye\n");
        assert!(!self.p("deep/dir/b.txt").exists());
        assert!(!self.p("deep").exists(), "created directories are removed again");
    }
}

#[test]
fn io_txn_round_trip_apply_and_rollback() {
    let fx = Fixture::new();
    let txn = fx.txn();
    let plan = txn.plan();
    assert_eq!(plan.label, "init");
    let actions: Vec<TxnAction> = plan.steps.iter().map(|s| s.action).collect();
    assert_eq!(
        actions,
        [
            TxnAction::Replace,
            TxnAction::Create,
            TxnAction::JsonMerge,
            TxnAction::Merge,
            TxnAction::Delete
        ]
    );
    assert!(plan.steps[0].diff.contains("-old\n+new\n"), "{}", plan.steps[0].diff);
    assert!(
        plan.steps[1].diff.starts_with("--- /dev/null\n"),
        "{}",
        plan.steps[1].diff
    );
    assert!(plan.steps[4].diff.contains("+++ /dev/null"), "{}", plan.steps[4].diff);
    assert!(!fx.journal.exists(), "planning writes nothing");
    // Plans and results show paths with `/` on every OS.
    assert!(plan.steps.iter().all(|s| !s.path.contains('\\')), "{:?}", plan.steps);
    assert!(
        plan.steps[1].path.ends_with("/deep/dir/b.txt"),
        "{}",
        plan.steps[1].path
    );

    let id = txn.id().to_string();
    let result = txn.apply().unwrap();
    assert_eq!(result.id, id);
    assert_eq!(result.applied.len(), 5);
    assert!(result.applied.iter().all(|p| !p.contains('\\')), "{:?}", result.applied);
    assert!(!result.journal.contains('\\'), "{}", result.journal);
    assert_eq!(result.json_edits.len(), 2);
    assert!(result.json_edits.iter().all(|e| e.file.ends_with("settings.json")));
    assert_eq!(read(&fx.p("a.txt")), "new\n");
    assert_eq!(read(&fx.p("deep/dir/b.txt")), "created\n");
    assert!(read(&fx.p(".claude/settings.json")).contains("Bash(git push *)"));
    assert_eq!(
        read(&fx.p("AGENTS.md")),
        "# Project\n\nOwn text.\n\n<!-- >>> caster rules -->\n- rule one\n<!-- <<< caster rules -->\n"
    );
    assert!(!fx.p("gone.txt").exists());

    let listed = Txn::list(&fx.journal);
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].id.as_str(), listed[0].state, listed[0].paths),
        (id.as_str(), TxnState::Applied, 5)
    );

    let back = Txn::rollback(&fx.journal, &id).unwrap();
    assert!(back.rolled_back);
    fx.originals_intact();
    assert_eq!(Txn::list(&fx.journal)[0].state, TxnState::RolledBack);
    let again = Txn::rollback(&fx.journal, &id).unwrap_err();
    assert_eq!(again.code, ErrorCode::TxnConflict);
    assert_eq!(
        Txn::rollback(&fx.journal, "nope").unwrap_err().code,
        ErrorCode::NotFound
    );
    assert_eq!(
        Txn::rollback(&fx.journal, "../x").unwrap_err().code,
        ErrorCode::NotFound
    );
}

fn corrupt_b(p: &Path) {
    if p.ends_with("b.txt") {
        fs::write(p, "corrupted\n").unwrap();
    }
}

#[test]
fn io_txn_readback_mismatch_undoes_every_step() {
    let fx = Fixture::new();
    let mut txn = fx.txn();
    txn.tamper_after_write(corrupt_b);
    let id = txn.id().to_string();
    let e = txn.apply().unwrap_err();
    assert_eq!(e.code, ErrorCode::TxnFailed);
    assert!(e.message.contains("did not read back"), "{}", e.message);
    fx.originals_intact();
    let listed = Txn::list(&fx.journal);
    assert_eq!(
        (listed[0].id.as_str(), listed[0].state),
        (id.as_str(), TxnState::Failed)
    );
}

#[test]
fn io_txn_second_apply_of_same_content_is_a_no_op() {
    let fx = Fixture::new();
    fx.txn().apply().unwrap();
    let mut again = fx.txn();
    // The deleted file is gone, so the second run would only re-create the same bytes: nothing to do.
    again.pending.retain(|p| !matches!(p, Pending::Delete { .. }));
    assert!(again.plan().steps.is_empty(), "{:?}", again.plan().steps);
}

#[test]
fn io_txn_refuses_create_over_other_content() {
    let fx = Fixture::new();
    let mut txn = Txn::begin(&fx.journal, "x").unwrap();
    txn.write(&fx.p("a.txt"), b"different\n".to_vec(), WriteMode::Create);
    let plan = txn.plan();
    assert!(plan.steps[0].diff.starts_with("refused:"), "{}", plan.steps[0].diff);
    assert_eq!(txn.try_plan().unwrap_err().code, ErrorCode::TxnConflict);
    assert_eq!(txn.apply().unwrap_err().code, ErrorCode::TxnConflict);
    assert!(!fx.journal.exists(), "a refused transaction writes no journal");
    assert_eq!(read(&fx.p("a.txt")), "old\n");
}

#[test]
fn io_txn_refuses_commented_settings() {
    let fx = Fixture::new();
    fs::write(fx.p(".claude/settings.json"), "{\n  // mine\n}\n").unwrap();
    let e = fx.txn().apply().unwrap_err();
    assert_eq!(e.code, ErrorCode::TxnConflict);
    assert!(e.message.contains("comments"), "{}", e.message);
    assert_eq!(read(&fx.p("a.txt")), "old\n");
}

#[test]
fn io_txn_rollback_refuses_a_changed_file_but_unmerges_settings() {
    let fx = Fixture::new();
    let mut txn = Txn::begin(&fx.journal, "x").unwrap();
    txn.write(&fx.p("a.txt"), b"new\n".to_vec(), WriteMode::Replace).write(
        &fx.p(".claude/settings.json"),
        br#"{"env": {"X": "1"}}"#.to_vec(),
        WriteMode::JsonMerge,
    );
    let id = txn.apply().unwrap().id;

    fs::write(fx.p("a.txt"), "edited by hand\n").unwrap();
    let e = Txn::rollback(&fx.journal, &id).unwrap_err();
    assert_eq!(e.code, ErrorCode::TxnConflict);
    assert!(e.message.contains("a.txt"), "{}", e.message);
    assert!(
        read(&fx.p(".claude/settings.json")).contains("\"X\""),
        "nothing was undone"
    );

    // The user restores a.txt's applied content and adds a key of their own to the settings file.
    fs::write(fx.p("a.txt"), "new\n").unwrap();
    let mut v: Value = serde_json::from_str(&read(&fx.p(".claude/settings.json"))).unwrap();
    v["model"] = Value::String("mine".into());
    fs::write(
        fx.p(".claude/settings.json"),
        serde_json::to_string_pretty(&v).unwrap() + "\n",
    )
    .unwrap();
    Txn::rollback(&fx.journal, &id).unwrap();
    assert_eq!(read(&fx.p("a.txt")), "old\n");
    let after: Value = serde_json::from_str(&read(&fx.p(".claude/settings.json"))).unwrap();
    assert_eq!(after["model"], "mine", "the user's own key stays");
    assert!(after.get("env").is_none(), "exactly the journaled entry is gone");
}

#[test]
fn io_txn_git_config_step_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let hermetic = caster_op::fakes::git_test_env(tmp.path());
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let mut init = Command::new("git");
    init.current_dir(&repo).args(["init", "-q"]);
    hermetic.apply(&mut init);
    assert!(init.status().unwrap().success());
    let env = GitEnv::new(hermetic.vars().iter().cloned(), hermetic.removed().iter().copied());
    let config = repo.join(".git").join("config");

    let mut txn = Txn::begin(&tmp.path().join("txn"), "hooks")
        .unwrap()
        .with_git_env(env.clone());
    txn.git_config(&config, "core.hooksPath", ".caster/hooks");
    let plan = txn.try_plan().unwrap();
    assert_eq!(plan.steps[0].action, TxnAction::GitConfig);
    assert!(
        plan.steps[0].diff.contains("+core.hooksPath = .caster/hooks"),
        "{}",
        plan.steps[0].diff
    );
    let id = txn.apply().unwrap().id;
    assert_eq!(
        config_get(&config, "core.hooksPath", &env).unwrap().as_deref(),
        Some(".caster/hooks")
    );

    Txn::rollback_with_env(&tmp.path().join("txn"), &id, &env).unwrap();
    assert_eq!(
        config_get(&config, "core.hooksPath", &env).unwrap(),
        None,
        "unset again"
    );

    let mut bad = Txn::begin(&tmp.path().join("txn"), "x").unwrap().with_git_env(env);
    bad.git_config(&config, "--evil", "1");
    assert!(bad.try_plan().is_err());
}

#[test]
fn io_txn_git_config_unset_step_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let hermetic = caster_op::fakes::git_test_env(tmp.path());
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let mut init = Command::new("git");
    init.current_dir(&repo).args(["init", "-q"]);
    hermetic.apply(&mut init);
    assert!(init.status().unwrap().success());
    let env = GitEnv::new(hermetic.vars().iter().cloned(), hermetic.removed().iter().copied());
    let config = repo.join(".git").join("config");
    config_set(&config, "core.hooksPath", ".caster/hooks", &env).unwrap();
    let journal = tmp.path().join("txn");

    let mut txn = Txn::begin(&journal, "unset").unwrap().with_git_env(env.clone());
    txn.git_config_unset(&config, "core.hooksPath");
    let plan = txn.try_plan().unwrap();
    assert!(
        plan.steps[0].diff.contains("-core.hooksPath = .caster/hooks"),
        "{}",
        plan.steps[0].diff
    );
    assert!(!plan.steps[0].diff.contains("\n+core"), "{}", plan.steps[0].diff);
    let id = txn.apply().unwrap().id;
    assert_eq!(config_get(&config, "core.hooksPath", &env).unwrap(), None);

    Txn::rollback_with_env(&journal, &id, &env).unwrap();
    assert_eq!(
        config_get(&config, "core.hooksPath", &env).unwrap().as_deref(),
        Some(".caster/hooks"),
        "rollback sets the old value back"
    );

    let mut none = Txn::begin(&journal, "noop").unwrap().with_git_env(env.clone());
    none.git_config_unset(&config, "core.neverSet");
    assert!(none.try_plan().unwrap().steps.is_empty(), "an unset key is no step");
}

#[cfg(unix)]
#[test]
fn io_txn_write_exec_sets_and_restores_the_mode() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let hook = fx.p(".caster/hooks/pre-commit");
    let mut txn = Txn::begin(&fx.journal, "hooks").unwrap();
    txn.write_exec(&hook, b"#!/bin/sh\nexit 0\n".to_vec(), WriteMode::Create)
        .write(&fx.p("a.txt"), b"plain\n".to_vec(), WriteMode::Replace);
    let id = txn.apply().unwrap().id;
    assert_eq!(fs::metadata(&hook).unwrap().permissions().mode() & 0o111, 0o111);
    assert_eq!(fs::metadata(fx.p("a.txt")).unwrap().permissions().mode() & 0o111, 0);
    Txn::rollback(&fx.journal, &id).unwrap();
    assert!(!hook.exists() && !fx.p(".caster").exists());
}

/// Links `link` to the directory `target`: a symlink on unix, a junction on Windows (no privilege needed).
fn link_dir(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|o| o.status.success())
    }
}

#[test]
fn txn_refuses_a_write_through_a_linked_directory_inside_its_root() {
    let fx = Fixture::new();
    let outside = fx._tmp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    assert!(link_dir(&outside, &fx.p(".caster")), "could not create the link");
    let mut t = Txn::begin(&fx.journal, "init").unwrap().confine(&fx.root);
    t.write(
        &fx.p(".caster/hooks/pre-commit"),
        b"#!/bin/sh\n".to_vec(),
        WriteMode::Create,
    );
    let e = t.apply().unwrap_err();
    assert_eq!(e.code, ErrorCode::TxnConflict, "{}", e.message);
    assert!(
        fs::read_dir(&outside).unwrap().next().is_none(),
        "a file was written outside the root"
    );

    // Without the confinement, or for a path outside the root, the same link is followed as before.
    let mut t = Txn::begin(&fx.journal, "init")
        .unwrap()
        .confine(&fx.root.join("elsewhere"));
    t.write(&fx.p(".caster/x.txt"), b"x\n".to_vec(), WriteMode::Create);
    t.apply().unwrap();
    assert!(outside.join("x.txt").is_file());
}

#[test]
fn txn_checks_a_path_spelled_differently_from_its_root() {
    let fx = Fixture::new();
    let outside = fx._tmp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    assert!(link_dir(&outside, &fx.p(".caster")), "could not create the link");
    // The canonical spelling: a verbatim `\\?\` prefix on Windows, the real path (no symlinked temp dir) on unix.
    let real = fs::canonicalize(&fx.root).unwrap();
    #[cfg_attr(not(windows), allow(unused_mut))] // only the Windows block below adds a spelling
    let mut spellings = vec![real.join(".caster").join("hooks").join("pre-commit")];
    #[cfg(windows)]
    {
        // Another letter case of the same directory.
        let upper = PathBuf::from(fx.root.to_string_lossy().to_uppercase());
        if upper != fx.root {
            spellings.push(upper.join(".caster").join("hooks").join("pre-commit"));
        }
    }
    for spelled in spellings {
        #[cfg(windows)]
        assert!(
            spelled.strip_prefix(&fx.root).is_err(),
            "{} is spelled as the root is",
            spelled.display()
        );
        let mut t = Txn::begin(&fx.journal, "init").unwrap().confine(&fx.root);
        t.write(
            &spelled,
            b"#!/bin/sh
"
            .to_vec(),
            WriteMode::Create,
        );
        let e = t.apply().unwrap_err();
        assert_eq!(e.code, ErrorCode::TxnConflict, "{}: {}", spelled.display(), e.message);
    }
    assert!(
        fs::read_dir(&outside).unwrap().next().is_none(),
        "a file was written outside the root"
    );
    // The match is by place, not by link: a sibling of the root is still outside it.
    assert!(crate::fsx::below_root(&fx.root, &fx._tmp.path().join("outside").join("x")).is_none());
}
