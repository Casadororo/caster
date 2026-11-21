//! `caster init`: the transaction on a fixture repository (architecture §16).

mod common;

use caster_adopt::InitOp;
use caster_contracts::ErrorCode;
use caster_contracts::adopt::TxnAction;
use caster_contracts::config::ProjectConfig;
use caster_contracts::input::{HooksMode, InitInput, PresetArg, UninstallScope};
use caster_io::fsx::remove_managed_block;
use caster_op::{EnvFacts, Op, Registry};
use common::{World, plan_lines, redact_version, snapshot_files, tree};
use serde_json::json;
use std::collections::BTreeMap;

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
        // The rendered config is a config this version reads; the generic preset's too, with the bootstrap gate.
        let cfg: ProjectConfig = toml::from_str(&w.read("caster.toml").unwrap()).unwrap();
        assert_eq!(cfg.project.id, "work");
        assert_eq!(cfg.git.hooks_path, ".caster/hooks");
        caster_core::config::Project::load(&w.root().join("caster.toml")).expect("a valid caster.toml");
        assert_eq!(out.bootstrap, *name == "generic", "{name}");
        assert_eq!(out.verify, caster_adopt::verify_command(&cfg.gate.verify), "{name}");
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

/// The hermetic git variables with `core.autocrlf` turned on, as on a Windows machine with Git's default setup
/// (the hermetic environment pins it off, above the repository's own config).
fn autocrlf_vars(w: &World) -> BTreeMap<String, String> {
    let mut vars: BTreeMap<String, String> = w
        .repo
        .git_env()
        .vars()
        .iter()
        .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
        .collect();
    let key = vars
        .iter()
        .find(|(k, v)| k.starts_with("GIT_CONFIG_KEY_") && v.as_str() == "core.autocrlf")
        .map(|(k, _)| k.replace("GIT_CONFIG_KEY_", "GIT_CONFIG_VALUE_"))
        .expect("the hermetic env pins core.autocrlf");
    vars.insert(key, "true".into());
    vars
}

/// git with `vars`; asserts success and gives back (stdout, stderr), trimmed.
fn git_with(w: &World, vars: &BTreeMap<String, String>, args: &[&str]) -> (String, String) {
    let out = w.repo.git_command().envs(vars).args(args).output().expect("spawn git");
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
    (text(&out.stdout), text(&out.stderr))
}

#[test]
fn adopt_init_on_an_autocrlf_checkout_adds_cleanly() {
    let w = World::new();
    let vars = autocrlf_vars(&w);
    let git = |args: &[&str]| git_with(&w, &vars, args);
    let mut ctx = w.ctx();
    ctx.env = EnvFacts::from_vars(vars.clone(), false, false);
    assert_eq!(git(&["config", "--get", "core.autocrlf"]).0, "true");
    // The adopter's own files, committed before init.
    w.write("README.md", "# Mine\r\n");
    w.write("sub/AGENTS.md", "Nested notes.\r\n");
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "own files"]);

    let mut input = InitInput::default();
    input.preset = PresetArg::Generic;
    let out = w.init_with(&ctx, input).expect("init applies");
    assert!(out.result.is_some());
    let (_, warnings) = git(&["add", "-A"]);
    assert!(!warnings.contains("CRLF"), "git add warned: {warnings}");
    git(&["diff", "--cached", "--check"]);

    // Every text file init wrote is LF in the work tree under an `eol=lf` rule, except CLAUDE.md; the adopter's
    // files keep the repository's own rules.
    let staged = git(&["diff", "--cached", "--name-only"]).0;
    let staged: Vec<&str> = staged.lines().collect();
    assert!(staged.len() >= 15, "{staged:?}");
    let attr = |path: &str| git(&["check-attr", "eol", "--", path]).0;
    for path in &staged {
        let bytes = std::fs::read(w.root().join(path)).unwrap();
        if *path == "CLAUDE.md" {
            // The root rules may not name it, so it takes the endings of this checkout: CRLF.
            assert!(attr(path).ends_with(": eol: unspecified"), "{}", attr(path));
            let text = String::from_utf8(bytes).unwrap();
            assert!(
                text.contains("\r\n") && !text.replace("\r\n", "").contains('\n'),
                "{text:?}"
            );
        } else {
            assert!(attr(path).ends_with(": eol: lf"), "{}", attr(path));
            assert!(!bytes.contains(&b'\r'), "{path} has a CR");
        }
    }
    let root_rules = w.read(".gitattributes").unwrap().to_lowercase();
    assert!(!root_rules.contains("claude"), "{root_rules}");
    for path in [
        "README.md",
        "sub/AGENTS.md",
        "sub/CLAUDE.md",
        "sub/caster.toml",
        "docs/other.md",
    ] {
        assert!(attr(path).ends_with(": eol: unspecified"), "{}", attr(path));
    }
    let ls = git(&["ls-files", "--eol", "--", "CLAUDE.md"]).0;
    assert!(ls.starts_with("i/lf "), "the index holds LF: {ls}");

    // A second init plans nothing, and uninstall removes what init wrote.
    let again = w.init_with(&ctx, InitInput::default()).expect("init runs");
    assert!(again.plan.steps.is_empty(), "{:?}", plan_lines(&again.plan));
    w.uninstall(UninstallScope::Project).unwrap();
    for path in ["CLAUDE.md", ".claude/.gitattributes", ".gitattributes"] {
        assert_eq!(w.read(path), None, "{path} is left");
    }
}

#[test]
fn adopt_init_on_an_autocrlf_checkout_keeps_the_endings_of_the_files_it_merges_into() {
    let w = World::new();
    let vars = autocrlf_vars(&w);
    let git = |args: &[&str]| git_with(&w, &vars, args);
    let mut ctx = w.ctx();
    ctx.env = EnvFacts::from_vars(vars.clone(), false, false);
    // The adopter's own files at the paths init merges into, committed on this checkout: LF in the index, CRLF
    // in the work tree.
    let own = [
        ("AGENTS.md", "# Our agents\r\n\r\nBe kind.\r\n"),
        ("CLAUDE.md", "Personal notes.\r\n"),
        (".gitignore", "/target\r\n"),
        (".gitattributes", "*.png binary\r\n"),
        (".claude/.gitignore", "local.json\r\n"),
        (".claude/settings.json", "{\r\n  \"model\": \"x\"\r\n}\r\n"),
    ];
    for (path, text) in own {
        w.write(path, text);
    }
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "own files"]);

    let mut input = InitInput::default();
    input.preset = PresetArg::Generic;
    let out = w.init_with(&ctx, input).expect("init applies");
    assert!(out.result.is_some());
    let (_, warnings) = git(&["add", "-A"]);
    assert!(!warnings.contains("CRLF"), "git add warned: {warnings}");
    git(&["diff", "--cached", "--check"]);

    // No rule pins them: each keeps CRLF in the work tree, with init's block merged in the same endings.
    let attr = |path: &str| git(&["check-attr", "eol", "--", path]).0;
    for (path, text) in own {
        assert!(attr(path).ends_with(": eol: unspecified"), "{}", attr(path));
        let now = w.read(path).unwrap();
        assert!(now.len() > text.len(), "{path} gained nothing: {now:?}");
        assert!(!now.replace("\r\n", "").contains('\n'), "{path} lost its CRLF: {now:?}");
    }
    let root_rules = w.read(".gitattributes").unwrap();
    for name in ["/AGENTS.md", "/.gitignore", "/.gitattributes"] {
        assert!(!root_rules.contains(&format!("{name} text")), "{root_rules}");
    }
    // What init created still gets its rule.
    for path in [
        "caster.toml",
        ".claude/.gitattributes",
        "docs/process/STATUS.md",
        ".caster/hooks/pre-commit",
    ] {
        assert!(attr(path).ends_with(": eol: lf"), "{}", attr(path));
    }
    let inner = w.read(".claude/.gitattributes").unwrap();
    assert!(inner.contains("\n/.gitattributes text eol=lf\n"), "{inner}");
    assert!(
        !inner.contains("/.gitignore") && !inner.contains("/settings.json"),
        "{inner}"
    );

    // A second init keeps the same rules: nothing to plan.
    let again = w.init_with(&ctx, InitInput::default()).expect("init runs");
    assert!(again.plan.steps.is_empty(), "{:?}", plan_lines(&again.plan));
}

/// E5a: `--verify <CMD>` writes the owner's gate command into a new `caster.toml`; on an existing one it is only the
/// value already there.
#[test]
fn init_writes_the_verify_it_is_given() {
    for preset in [PresetArg::Generic, PresetArg::Rust] {
        let w = World::new();
        let mut input = InitInput::default();
        input.preset = preset;
        input.verify = Some("  make check && make lint ".into());
        let out = w.init_with(&w.ctx(), input).unwrap();
        assert!(out.result.is_some());
        assert_eq!(out.verify, "make check && make lint", "trimmed");
        assert!(!out.bootstrap, "the owner's command is no bootstrap");
        let cfg = caster_core::config::Project::load(&w.root().join("caster.toml"))
            .expect("a valid caster.toml")
            .cfg;
        assert_eq!(
            caster_adopt::verify_command(&cfg.gate.verify),
            "make check && make lint"
        );
        let hook = w.read(".caster/hooks/pre-commit").unwrap();
        assert!(hook.contains("make check && make lint"), "the gate hook runs it");

        // Again with the same command: nothing changes. Another one is the config's to change.
        let mut same = InitInput::default();
        same.verify = Some("make check && make lint".into());
        let again = w.init_with(&w.ctx(), same).unwrap();
        assert!(again.plan.steps.is_empty(), "{:?}", plan_lines(&again.plan));
        assert_eq!(again.verify, "make check && make lint");
        let mut other = InitInput::default();
        other.verify = Some("make test".into());
        let e = w.init_with(&w.ctx(), other).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage);
        assert!(
            e.message.contains("caster.toml already sets gate.verify"),
            "{}",
            e.message
        );
    }
    // One line, not empty, at most 1000 characters; refused before anything is written.
    let w = World::new();
    let long = "x".repeat(1001);
    for bad in ["", "   ", "make\ntest", "make\rtest", long.as_str()] {
        let mut input = InitInput::default();
        input.preset = PresetArg::Generic;
        input.verify = Some(bad.to_string());
        let e = w.init_with(&w.ctx(), input).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{bad:?}");
    }
    assert!(w.read("caster.toml").is_none());
    // The plan shows the command it would write.
    let mut input = InitInput::default();
    input.preset = PresetArg::Generic;
    input.verify = Some("npm test".into());
    let plan = w.init_with(&w.ctx_no_yes(), input).unwrap();
    assert!(plan.result.is_none());
    assert_eq!((plan.verify.as_str(), plan.bootstrap), ("npm test", false));
    let created = plan.plan.steps.iter().find(|s| s.path == "caster.toml").unwrap();
    assert!(created.diff.contains("+verify = \"npm test\""), "{}", created.diff);
}

/// E5a: a preset with no gate command (generic) and no `--verify` gets the bootstrap, which passes until the owner
/// replaces it; a preset's own command is kept.
#[test]
fn init_writes_the_bootstrap_when_the_preset_has_none() {
    let w = World::new();
    let plan = w.init_with(&w.ctx_no_yes(), {
        let mut i = InitInput::default();
        i.preset = PresetArg::Generic;
        i
    });
    let plan = plan.unwrap();
    assert!(plan.bootstrap);
    assert_eq!(plan.verify, caster_adopt::BOOTSTRAP_VERIFY);
    let out = w.init(PresetArg::Generic);
    assert!(out.bootstrap && out.result.is_some());
    assert_eq!(out.verify, caster_adopt::BOOTSTRAP_VERIFY);
    let cfg = caster_core::config::Project::load(&w.root().join("caster.toml"))
        .expect("the bootstrap makes the generic config valid")
        .cfg;
    assert_eq!(
        caster_adopt::verify_command(&cfg.gate.verify),
        caster_adopt::BOOTSTRAP_VERIFY
    );
    assert!(caster_adopt::BOOTSTRAP_VERIFY.starts_with("echo "), "it passes");
    assert!(
        w.read(".caster/hooks/pre-commit")
            .unwrap()
            .contains("bootstrap gate, no build yet")
    );
    // A second init reads the same bootstrap back from caster.toml.
    let again = w.init(PresetArg::Auto);
    assert!(again.bootstrap && again.plan.steps.is_empty());

    // The rust preset's own command stays.
    let w = World::new();
    let out = w.init(PresetArg::Rust);
    assert!(!out.bootstrap);
    assert_ne!(out.verify, caster_adopt::BOOTSTRAP_VERIFY);
    assert!(!out.verify.is_empty());

    // A caster.toml that omits gate.verify still fails validation: the bootstrap is init's, not the defaults'.
    let w = World::new();
    w.write(
        "caster.toml",
        "schema = 1\n\n[project]\nid = \"work\"\n\n[gate]\nfast = \"\"\n",
    );
    let e = caster_core::config::Project::load(&w.root().join("caster.toml")).unwrap_err();
    assert!(e.message.contains("gate.verify is required"), "{}", e.message);
}
