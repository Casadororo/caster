//! `caster init`: the transaction on a fixture repository (architecture §16).

mod common;

use caster_adopt::InitOp;
use caster_contracts::ErrorCode;
use caster_contracts::adopt::TxnAction;
use caster_contracts::config::ProjectConfig;
use caster_contracts::input::{HooksMode, InitInput, PresetArg};
use caster_io::fsx::remove_managed_block;
use caster_op::{Op, Registry};
use common::{World, plan_lines, redact_version, snapshot_files, tree};
use serde_json::json;

const PRESETS: &[(PresetArg, &str)] = &[
    (PresetArg::Rust, "rust"),
    (PresetArg::Node, "node"),
    (PresetArg::Python, "python"),
    (PresetArg::Go, "go"),
    (PresetArg::Dotnet, "dotnet"),
    (PresetArg::Generic, "generic"),
];

#[test]
fn adopt_init_yes_on_an_empty_repo_for_every_preset() {
    for (arg, name) in PRESETS {
        let w = World::new();
        let out = w.init(*arg);
        assert_eq!(out.preset, *name);
        let result = out.result.as_ref().expect("applied");
        assert!(!result.id.is_empty());
        assert!(out.chained.is_empty());
        assert!(!out.lfs);
        let mut golden = format!("preset: {name}\n\nplan:\n");
        for l in plan_lines(&out.plan) {
            golden.push_str(&format!("  {l}\n"));
        }
        golden.push_str("\nfiles:\n");
        for f in tree(w.root()) {
            golden.push_str(&format!("  {f}\n"));
        }
        golden.push_str(&format!(
            "\ncore.hooksPath = {}\n\ncaster.toml:\n{}",
            w.config("core.hooksPath").unwrap_or_default(),
            redact_version(&w.read("caster.toml").unwrap())
        ));
        insta::assert_snapshot!(format!("init_tree_{name}"), golden);
        if cfg!(windows) {
            assert_eq!(w.config("core.longpaths").as_deref(), Some("true"));
        }
        // The rendered config is a config this version reads (the generic preset leaves the gate to the owner).
        let cfg: ProjectConfig = toml::from_str(&w.read("caster.toml").unwrap()).unwrap();
        assert_eq!(cfg.project.id, "work");
        assert_eq!(cfg.git.hooks_path, ".caster/hooks");
        if *name != "generic" {
            caster_core::config::Project::load(&w.root().join("caster.toml")).expect("a valid caster.toml");
        }
    }
}

#[test]
fn adopt_second_init_is_a_no_op() {
    for preset in [PresetArg::Rust, PresetArg::Generic] {
        let w = World::new();
        let first = w.init(preset);
        assert!(first.result.is_some());
        let before = snapshot_files(w.root());
        let second = w.init(PresetArg::Auto);
        assert!(second.plan.steps.is_empty(), "{:?}", plan_lines(&second.plan));
        assert!(second.result.is_none(), "nothing applied, nothing journaled");
        assert_eq!(snapshot_files(w.root()), before);
    }
}

#[test]
fn adopt_init_merges_only_the_marked_blocks_into_existing_agent_files() {
    let w = World::new();
    let agents = "# My project\n\nOur own agreement.\n\n## Build\n\nmake all\n";
    let claude = "Personal notes for Claude.\n";
    w.write("AGENTS.md", agents);
    w.write("CLAUDE.md", claude);
    let out = w.init(PresetArg::Rust);
    let lines = plan_lines(&out.plan);
    assert!(lines.contains(&"merge AGENTS.md".to_string()), "{lines:?}");
    assert!(lines.contains(&"merge CLAUDE.md".to_string()), "{lines:?}");
    let after = w.read("AGENTS.md").unwrap();
    assert!(after.starts_with(agents), "the owner's text stays first and unchanged");
    assert!(after.contains("<!-- >>> caster agents -->") && after.contains("<!-- >>> caster rules -->"));
    assert!(
        !after.contains("working agreement for agents"),
        "the unmarked template text is not added"
    );
    let stripped = remove_managed_block(&remove_managed_block(&after, "rules", "<!--"), "agents", "<!--");
    assert_eq!(stripped, agents, "only the marked blocks were added");
    let after = w.read("CLAUDE.md").unwrap();
    let stripped = remove_managed_block(&remove_managed_block(&after, "claude-rules", "<!--"), "claude", "<!--");
    assert_eq!(stripped, claude);

    // An outdated block is replaced in place; the text around it stays.
    let edited = after.replace("@AGENTS.md", "@AGENTS.md\nan outdated line") + "\nMore notes.\n";
    w.write("CLAUDE.md", &edited);
    let again = w.init(PresetArg::Auto);
    assert_eq!(plan_lines(&again.plan), ["merge CLAUDE.md"]);
    let fixed = w.read("CLAUDE.md").unwrap();
    assert!(!fixed.contains("an outdated line"));
    assert!(fixed.starts_with(claude) && fixed.ends_with("\nMore notes.\n"));
}

#[test]
fn adopt_init_plan_writes_nothing_without_yes() {
    let w = World::new();
    let before = snapshot_files(w.root());
    let mut input = InitInput::default();
    input.preset = PresetArg::Rust;
    let out = w.init_with(&w.ctx_no_yes(), input.clone()).unwrap();
    assert!(out.result.is_none());
    assert!(!out.plan.steps.is_empty());
    let created = out
        .plan
        .steps
        .iter()
        .find(|s| s.path == "caster.toml")
        .expect("caster.toml planned");
    assert_eq!(created.action, TxnAction::Create);
    assert!(
        created.diff.starts_with("--- /dev/null\n+++ b/caster.toml\n"),
        "{}",
        created.diff
    );
    assert_eq!(snapshot_files(w.root()), before);
    assert_eq!(w.config("core.hooksPath"), None);
    assert!(!w.ops_root.exists(), "no journal either");

    // The registry's plan mode is the same: the plan, nothing written.
    let mut r = Registry::new();
    caster_adopt::register(&mut r);
    let mut ctx = w.ctx();
    ctx.opts.plan = true;
    let rendered = r.run_json(&ctx, "init", json!({"preset": "rust"})).unwrap();
    assert!(rendered.json["result"].is_null());
    assert!(rendered.text.contains("nothing written"), "{}", rendered.text);
    assert!(rendered.text.contains("+++ b/caster.toml"), "the text shows the diffs");
    assert_eq!(snapshot_files(w.root()), before);
}

#[test]
fn init_chains_existing_hooks() {
    let w = World::new();
    w.write(
        "caster.toml",
        "schema = 1\n\n[project]\nid = \"work\"\n\n[gate]\nverify = \"true\"\nfast = \"\"\n",
    );
    let marker = |name: &str| format!("#!/bin/sh\necho ran > \"$(git rev-parse --show-toplevel)/{name}\"\n");
    w.write("old-hooks/pre-commit", &marker("old-pre-commit-ran"));
    w.write("old-hooks/commit-msg", &marker("old-commit-msg-ran"));
    let git_hooks = w.root().join(".git").join("hooks");
    std::fs::create_dir_all(&git_hooks).unwrap();
    std::fs::write(git_hooks.join("pre-commit"), marker("git-pre-commit-ran")).unwrap();
    std::fs::write(git_hooks.join("pre-commit.sample"), "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for f in [
            w.root().join("old-hooks/pre-commit"),
            w.root().join("old-hooks/commit-msg"),
            git_hooks.join("pre-commit"),
        ] {
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    w.git(&["config", "core.hooksPath", "old-hooks"]).unwrap();

    // `--hooks refuse` refuses instead, naming what runs.
    let mut refuse = InitInput::default();
    refuse.hooks = HooksMode::Refuse;
    let e = w.init_with(&w.ctx(), refuse).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid);
    assert!(e.message.contains("core.hooksPath old-hooks"), "{}", e.message);
    assert_eq!(
        w.config("core.hooksPath").as_deref(),
        Some("old-hooks"),
        "nothing changed"
    );

    let out = w.init(PresetArg::Auto);
    assert_eq!(out.chained.len(), 2, "{:?}", out.chained);
    assert!(out.chained[0].contains("old-hooks"));
    assert!(out.chained[1].contains(".git/hooks"));
    let cfg: ProjectConfig = toml::from_str(&w.read("caster.toml").unwrap()).unwrap();
    assert_eq!(cfg.git.hooks_chain, ["old-hooks", ".git/hooks"]);
    assert!(
        w.read("caster.toml").unwrap().contains("verify = \"true\""),
        "the owner's config is kept"
    );
    assert_eq!(w.config("core.hooksPath").as_deref(), Some(".caster/hooks"));
    assert!(
        w.read(".caster/hooks/commit-msg").is_some(),
        "a passthrough for the chained commit-msg"
    );

    w.write("src.txt", "hello\n");
    w.git(&["add", "-A"]).unwrap();
    w.git(&["commit", "-q", "-m", "First change"])
        .expect("the commit goes through the gate and the chain");
    for m in ["old-pre-commit-ran", "git-pre-commit-ran", "old-commit-msg-ran"] {
        assert!(w.root().join(m).is_file(), "{m}: the chained hook ran");
    }
    let log = std::fs::read_to_string(w.root().join(".git").join("caster").join("gate.log")).unwrap_or_default();
    assert!(log.starts_with("pass ") || log.is_empty(), "{log}");

    // A failing chained hook fails the commit.
    std::fs::write(w.root().join("old-hooks/pre-commit"), "#!/bin/sh\nexit 3\n").unwrap();
    w.write("src.txt", "hello again\n");
    w.git(&["add", "-A"]).unwrap();
    assert!(w.git(&["commit", "-q", "-m", "Second change"]).is_err());
}

#[test]
fn init_delegates_lfs() {
    let w = World::new();
    w.write(".gitattributes", "*.bin filter=lfs diff=lfs merge=lfs -text\n");
    // The hook `git lfs install` writes: replaced by caster's delegate, never chained (LFS would run twice).
    let git_hooks = w.root().join(".git").join("hooks");
    std::fs::create_dir_all(&git_hooks).unwrap();
    std::fs::write(
        git_hooks.join("pre-push"),
        "#!/bin/sh\ncommand -v git-lfs >/dev/null 2>&1 || { echo >&2 \"\\nThis repository is configured for Git LFS but 'git-lfs' was not found on your path.\\n\"; exit 2; }\ngit lfs pre-push \"$@\"\n",
    )
    .unwrap();
    let out = w.init(PresetArg::Rust);
    assert!(out.lfs);
    assert!(out.chained.is_empty(), "{:?}", out.chained);
    for hook in ["post-checkout", "post-commit", "post-merge"] {
        let text = w
            .read(&format!(".caster/hooks/{hook}"))
            .unwrap_or_else(|| panic!("{hook} delegate"));
        assert!(text.starts_with("#!/bin/sh\n"));
        assert!(text.contains(&format!("git lfs {hook} \"$@\"")), "{hook}: {text}");
        assert!(
            text.contains("was not found on your path"),
            "fails with LFS's own message"
        );
    }
    let pre_push = w.read(".caster/hooks/pre-push").unwrap();
    assert!(pre_push.contains("git lfs pre-push \"$@\""));
    assert!(
        w.read(".gitattributes").unwrap().starts_with("*.bin filter=lfs"),
        "the LFS attributes stay"
    );

    // Without LFS there is no delegate.
    let plain = World::new();
    let out = plain.init(PresetArg::Rust);
    assert!(!out.lfs);
    assert!(plain.read(".caster/hooks/post-checkout").is_none());
    assert!(!plain.read(".caster/hooks/pre-push").unwrap().contains("git lfs"));
}

#[test]
fn init_writes_no_executables() {
    let w = World::new();
    w.init(PresetArg::Rust);
    for rel in tree(w.root()) {
        let bytes = std::fs::read(w.root().join(&rel)).unwrap();
        assert!(!bytes.contains(&0), "{rel}: no binary content");
        assert!(std::str::from_utf8(&bytes).is_ok(), "{rel}: plain UTF-8 text");
        for magic in [&b"MZ"[..], b"\x7fELF", b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe"] {
            assert!(!bytes.starts_with(magic), "{rel}: not an executable binary");
        }
        let script = bytes.starts_with(b"#!");
        let hook = rel.starts_with(".caster/hooks/");
        assert_eq!(script, hook, "{rel}: only the generated hooks are scripts");
        if hook {
            assert!(bytes.starts_with(b"#!/bin/sh\n"), "{rel}: a POSIX sh hook");
            assert!(!bytes.contains(&b'\r'), "{rel}: LF endings");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(w.root().join(&rel)).unwrap().permissions().mode();
            assert_eq!(
                mode & 0o111 != 0,
                hook,
                "{rel}: only the generated hooks are executable"
            );
        }
    }
}

#[test]
fn adopt_init_executor_and_language_flags() {
    let w = World::new();
    let mut input = InitInput::default();
    input.preset = PresetArg::Rust;
    input.lang = Some("pt-BR".into());
    input.id = Some("acme-api".into());
    input.executors = vec!["kimi".into()];
    let out = w.init_with(&w.ctx(), input).unwrap();
    assert!(out.result.is_some());
    let cfg: ProjectConfig = toml::from_str(&w.read("caster.toml").unwrap()).unwrap();
    assert_eq!(cfg.project.id, "acme-api");
    assert_eq!(cfg.project.owner_language, "pt-BR");
    let kimi = &cfg.executors["kimi"];
    assert!(kimi.enabled);
    assert_eq!(kimi.tools, ["git", "cargo", "rustc"]);
    assert!(
        w.ops_root.join("acme-api").join("txn").is_dir(),
        "journaled in the project's ops dir"
    );

    // On an adopted repository, `--executor` adds the block and nothing else.
    let mut more = InitInput::default();
    more.executors = vec!["codex".into()];
    let out = w.init_with(&w.ctx(), more).unwrap();
    assert_eq!(plan_lines(&out.plan), ["replace caster.toml"]);
    let cfg: ProjectConfig = toml::from_str(&w.read("caster.toml").unwrap()).unwrap();
    assert!(cfg.executors.contains_key("codex") && cfg.executors.contains_key("kimi"));

    let mut bad = InitInput::default();
    bad.id = Some("other".into());
    assert_eq!(w.init_with(&w.ctx(), bad).unwrap_err().code, ErrorCode::Usage);
    let mut bad = InitInput::default();
    bad.executors = vec!["Bad Name".into()];
    assert_eq!(w.init_with(&w.ctx(), bad).unwrap_err().code, ErrorCode::Usage);
}

#[test]
fn adopt_init_refuses_outside_a_repository_and_in_a_linked_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let w = World::new();
    let mut ctx = w.ctx();
    ctx.cwd = tmp.path().to_path_buf();
    let e = InitOp::run(&ctx, InitInput::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);

    let wt = w.repo.scratch().join("lane");
    w.git(&["worktree", "add", "-q", "-b", "lane-x", &wt.to_string_lossy()])
        .unwrap();
    let mut ctx = w.ctx();
    ctx.cwd = wt;
    let e = InitOp::run(&ctx, InitInput::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(e.message.contains("main checkout"), "{}", e.message);
}

#[test]
fn adopt_init_text_lists_the_steps() {
    let w = World::new();
    let mut r = Registry::new();
    caster_adopt::register(&mut r);
    let rendered = r.run_json(&w.ctx(), "init", json!({"preset": "go"})).unwrap();
    assert!(rendered.text.starts_with("init: preset go\n"), "{}", rendered.text);
    assert!(rendered.text.contains("create     caster.toml"), "{}", rendered.text);
    assert!(rendered.text.contains("undo: caster rollback "), "{}", rendered.text);
    assert!(
        !rendered.text.contains("+++ b/"),
        "an applied plan is listed, not diffed"
    );
    if cfg!(windows) {
        assert!(
            rendered.text.contains(
                "git add --chmod=+x .caster/hooks/pre-commit .caster/hooks/pre-push
"
            ),
            "{}",
            rendered.text
        );
    }
    // A second init writes nothing, so it has no hook to commit either.
    let again = r.run_json(&w.ctx(), "init", json!({})).unwrap();
    assert!(again.text.contains("nothing to change"), "{}", again.text);
    assert!(!again.text.contains("--chmod"), "{}", again.text);
}

#[test]
fn rollback_list_of_one_transaction_does_not_claim_to_have_skipped_a_restore() {
    let w = World::new();
    let mut r = Registry::new();
    caster_adopt::register(&mut r);
    r.run_json(&w.ctx(), "init", json!({"preset": "go"})).unwrap();
    let listed = r.run_json(&w.ctx(), "rollback", json!({"list": true})).unwrap();
    assert!(!listed.text.contains("nothing restored"), "{}", listed.text);
    assert_eq!(listed.json["listed"], json!(true), "{}", listed.json);
}
