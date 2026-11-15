//! R-EXEC-01, the sandbox layers (architecture §12.2): the separate sparse clone, the guard spec and its leak lint,
//! `executor install` into the isolated home, and the PATH shim.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::adopt::CheckStatus;
use caster_exec::{DISABLED_PUSH_URL, InstallOpts};
use caster_io::fsx::Txn;
use caster_policy::{CommandMatch, FailMode, GuardSpec};
use common::{EXEC, ID, World, names, slice_id};
use std::path::Path;

/// Every file of a tree, relative, with forward slashes, `.git` left out.
fn files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn exec_sparse_tree_hides_primary() {
    let w = World::new();
    let ctx = w.ctx();
    let env = w.env(&ctx);
    caster_exec::clone_for(&ctx, &env).unwrap();

    let tree = files(&w.clone);
    for hidden in [
        "CLAUDE.md",
        ".claude/settings.json",
        "docs/process/STATUS.md",
        ".caster/notes.txt",
        "caster.toml",
    ] {
        assert!(!tree.contains(&hidden.to_string()), "{hidden} is visible: {tree:?}");
    }
    assert!(!w.clone.join(".claude").exists());
    assert!(!w.clone.join("docs").join("process").exists());
    for shown in ["AGENTS.md", "src/lib.rs", "docs/guide.md", ".caster/hooks/pre-push"] {
        assert!(tree.contains(&shown.to_string()), "{shown} is missing: {tree:?}");
    }
    // The history still has the hidden files; only the tree hides them.
    assert!(w.clone_git(&["ls-files"]).lines().any(|l| l == "CLAUDE.md"));

    // A separate repository: its own .git directory, no borrowed objects, pushes disabled, the project's hooks.
    assert!(w.clone.join(".git").is_dir());
    assert!(
        !w.clone
            .join(".git")
            .join("objects")
            .join("info")
            .join("alternates")
            .exists()
    );
    assert_eq!(
        w.clone_git(&["config", "--get", "remote.origin.pushurl"]),
        DISABLED_PUSH_URL
    );
    assert_eq!(w.clone_git(&["config", "--get", "core.hooksPath"]), ".caster/hooks");
    assert_eq!(
        w.clone_git(&["config", "--get", "remote.origin.url"]),
        w.repo.origin().to_string_lossy()
    );
    let push = w
        .repo
        .git_env()
        .git(&w.clone)
        .args(["push", "--no-verify", "origin", "main"])
        .output()
        .unwrap();
    assert!(!push.status.success(), "a push from the clone fails");
    assert_eq!(w.clone_git(&["rev-parse", "HEAD"]), w.repo.head());
    let exclude = std::fs::read_to_string(w.clone.join(".git").join("info").join("exclude")).unwrap();
    assert!(
        exclude.lines().any(|l| l == "/build/"),
        "the scratch dir is ignored: {exclude}"
    );

    // The executor branch starts at the origin's integration head.
    let branch = caster_exec::prepare_branch(&ctx, &env, &slice_id()).unwrap();
    assert_eq!(branch, format!("{EXEC}/{ID}"));
    assert_eq!(
        w.clone_git(&["rev-parse", &format!("refs/heads/{EXEC}/{ID}")]),
        w.repo.head()
    );
    assert_eq!(w.clone_git(&["symbolic-ref", "--short", "HEAD"]), branch);

    // The visible tree passes the leak lint.
    assert_eq!(caster_exec::tree_leaks(&ctx, &env).unwrap(), Vec::new());
}

#[test]
fn exec_clone_refreshes_and_refuses_what_is_not_a_separate_clone() {
    let w = World::new();
    let mut ctx = w.ctx();
    let env = w.env(&ctx);
    caster_exec::clone_for(&ctx, &env).unwrap();
    caster_exec::clone_for(&ctx, &env).unwrap();

    // A new integration commit reaches the clone on refresh; the hide list grows the sparse patterns.
    let w = w.commit("Add notes", &[("notes/private.md", "notes\n")]);
    let head = w.repo.head();
    if let Some(p) = ctx.project.as_mut() {
        p.config.executors.get_mut(EXEC).unwrap().hide = vec!["notes/".into()];
    }
    let env = w.env(&ctx);
    caster_exec::clone_for(&ctx, &env).unwrap();
    assert_eq!(w.clone_git(&["rev-parse", "refs/remotes/origin/main"]), head);
    let sparse = std::fs::read_to_string(w.clone.join(".git").join("info").join("sparse-checkout")).unwrap();
    assert!(sparse.lines().any(|l| l == "!/notes/"), "{sparse}");
    let branch = caster_exec::prepare_branch(&ctx, &env, &slice_id()).unwrap();
    assert_eq!(w.clone_git(&["rev-parse", &branch]), head);
    assert!(!w.clone.join("notes").exists(), "a hidden path stays out of the tree");

    // A directory that is not a clone of the origin is refused, and so is a worktree of the primary.
    let mut other = env.clone();
    other.clone = w.repo.scratch().join("exec").join("other");
    std::fs::create_dir_all(other.clone.join("x")).unwrap();
    let e = caster_exec::clone_for(&ctx, &other).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid, "{}", e.message);
    let wt = w.repo.scratch().join("exec").join("wt");
    w.repo
        .git(&["worktree", "add", "-q", "--detach", &wt.to_string_lossy()]);
    other.clone = wt;
    let e = caster_exec::clone_for(&ctx, &other).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid);
    assert!(e.message.contains("not a separate clone"), "{}", e.message);
}

#[test]
fn exec_resolve_keeps_the_executor_apart_from_the_primary() {
    let w = World::new();
    let mut ctx = w.ctx();
    let ok = caster_exec::resolve(&ctx, EXEC).unwrap();
    assert_eq!(ok.kind, "kimi");
    assert_eq!(ok.env.integration, "main");
    // A clone inside the primary repository, or a home inside the ops root, is refused.
    for (clone, home) in [
        (w.root().join("exec-clone"), w.home.clone()),
        (w.clone.clone(), w.ops_root.join("home")),
        (w.clone.clone(), w.agent_home.join("exec")),
        (w.clone.clone(), w.clone.join("home")),
    ] {
        ctx.user.executors[0].clone = clone.to_string_lossy().into_owned();
        ctx.user.executors[0].home = home.to_string_lossy().into_owned();
        let e = caster_exec::resolve(&ctx, EXEC).unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigInvalid, "{}", e.message);
    }
    // An executor the project does not allow, or this machine does not configure, is not found.
    assert_eq!(
        caster_exec::resolve(&ctx, "codex").unwrap_err().code,
        ErrorCode::NotFound
    );
    ctx.user.executors.clear();
    assert_eq!(caster_exec::resolve(&ctx, EXEC).unwrap_err().code, ErrorCode::NotFound);
}

#[test]
fn exec_guard_spec_passes_leak_lint() {
    let w = World::new();
    let ctx = w.ctx();
    let env = w.env(&ctx);
    let spec = caster_exec::guard_spec(&ctx, &env);
    assert_eq!(spec.clone, w.clone);
    assert_eq!(spec.remote, "origin");
    assert_eq!(spec.integration, "main");
    assert_eq!(spec.hooks_path, ".caster/hooks");
    assert_eq!(spec.fail, FailMode::Closed);
    assert!(!spec.denied_commands.is_empty());
    assert!(
        spec.denied_commands
            .iter()
            .all(|c| matches!(c, CommandMatch::Sha256 { basename_sha256 } if basename_sha256.len() == 64)),
        "the denied commands are hashes only"
    );
    for dir in &spec.read_also {
        assert!(dir.starts_with(&w.home), "{} lies in the executor home", dir.display());
    }

    let json = serde_json::to_string_pretty(&spec).unwrap();
    let back: GuardSpec = serde_json::from_str(&json).unwrap();
    assert_eq!(back, spec);
    // The primary's paths and the static terms are absent: everything outside the clone is denied by default.
    for p in [w.root(), &w.ops, &w.ops_root, &w.agent_home, &w.real_home] {
        assert!(!names(&json, p), "{} in {json}", p.display());
    }
    assert_eq!(caster_exec::leaks(&ctx, &env, "guard-policy.json", &json), Vec::new());
    let lower = json.to_lowercase();
    for name in ["cockpit", "\"caster\"", "credentials", "projects/"] {
        assert!(!lower.contains(name), "{name} in {json}");
    }

    // The vendor blocks pass the same lint.
    w.prepare(&ctx);
    let config = std::fs::read_to_string(w.home.join("config.toml")).unwrap();
    assert!(config.contains("# >>> caster guard"), "{config}");
    assert_eq!(caster_exec::leaks(&ctx, &env, "config.toml", &config), Vec::new());
    let written = std::fs::read_to_string(caster_exec::paths::policy_path(&w.home)).unwrap();
    assert_eq!(
        caster_exec::leaks(&ctx, &env, "guard-policy.json", &written),
        Vec::new()
    );
    assert_eq!(serde_json::from_str::<GuardSpec>(&written).unwrap(), spec);

    // A forbidden term of the project is found, and so is a primary path.
    let mut env2 = env.clone();
    env2.project.forbidden_terms = vec!["acme-secret".into()];
    assert_eq!(caster_exec::leaks(&ctx, &env2, "f", "the acme-secret plan").len(), 1);
    let leak = format!("see {}", w.root().join("docs").display());
    assert_eq!(caster_exec::leaks(&ctx, &env, "f", &leak).len(), 1);
    assert_eq!(caster_exec::leaks(&ctx, &env, "f", "ask the Orchestrator").len(), 1);
}

#[test]
fn exec_install_round_trip_restores_an_invalid_vendor_config() {
    let w = World::new();
    let ctx = w.ctx();
    let r = w.resolved(&ctx);
    let opts = w.install_opts();

    // A vendor config of the user's own: kept, with the block added after it.
    std::fs::create_dir_all(&w.home).unwrap();
    let config = w.home.join("config.toml");
    let original = "default_model = \"k2\"\n\n[providers.local]\ntype = \"kimi\"\napi_key = \"sk-canary-value\"\n";
    std::fs::write(&config, original).unwrap();

    // The plan writes nothing, and never quotes the vendor config's own lines.
    let mut plan_ctx = w.ctx();
    plan_ctx.opts.plan = true;
    let planned = caster_exec::install(&plan_ctx, &r, &opts).unwrap();
    assert!(planned.result.is_none());
    assert!(!caster_exec::paths::policy_path(&w.home).exists());
    let shown = serde_json::to_string(&planned).unwrap();
    assert!(
        !shown.contains("sk-canary-value"),
        "the plan quotes the vendor config: {shown}"
    );
    assert!(shown.contains("caster guard"), "{shown}");

    let out = caster_exec::install(&ctx, &r, &opts).unwrap();
    let result = out.result.clone().expect("applied");
    assert!(!serde_json::to_string(&out).unwrap().contains("sk-canary-value"));
    let merged = std::fs::read_to_string(&config).unwrap();
    assert!(merged.starts_with(original), "the user's lines stay first: {merged}");
    assert!(merged.contains("# >>> caster guard") && merged.contains("# <<< caster guard"));
    let table: toml::Table = toml::from_str(&merged).unwrap();
    assert_eq!(table["hooks"][0]["event"].as_str(), Some("PreToolUse"));
    let command = table["hooks"][0]["command"].as_str().unwrap();
    assert!(
        command.contains("check --policy") && command.ends_with("--format toolcall"),
        "{command}"
    );
    for f in [
        caster_exec::paths::guard_path(&w.home),
        caster_exec::paths::policy_path(&w.home),
        caster_exec::paths::user_dir(&w.home).join(".gitconfig"),
        caster_exec::paths::caster_dir(&w.home).join(caster_exec::launcher_name()),
        caster_exec::paths::shim_dir(&w.home),
        caster_exec::paths::tmp_dir(&w.home),
    ] {
        assert!(f.exists(), "{} was written", f.display());
    }
    assert_eq!(
        std::fs::read(caster_exec::paths::guard_path(&w.home)).unwrap(),
        std::fs::read(&w.fake_exec).unwrap(),
        "the guard copy is byte-identical"
    );
    let gitconfig = std::fs::read_to_string(caster_exec::paths::user_dir(&w.home).join(".gitconfig")).unwrap();
    assert!(gitconfig.contains("[credential]\n\thelper =\n"), "{gitconfig}");
    assert!(gitconfig.contains(&format!("directory = {}", w.clone.to_string_lossy().replace('\\', "/"))));
    let launcher =
        std::fs::read_to_string(caster_exec::paths::caster_dir(&w.home).join(caster_exec::launcher_name())).unwrap();
    assert!(launcher.contains("CASTER_SANDBOX"), "{launcher}");
    assert!(!names(&launcher, &w.real_home), "{launcher}");

    // Installing again changes nothing.
    let again = caster_exec::install(&ctx, &r, &opts).unwrap();
    assert!(again.plan.steps.is_empty(), "{:?}", again.plan.steps);

    // The journal restores the original vendor config byte for byte.
    Txn::rollback(&caster_exec::paths::caster_dir(&w.home).join("txn"), &result.id).unwrap();
    assert_eq!(std::fs::read_to_string(&config).unwrap(), original);
    assert!(!caster_exec::paths::policy_path(&w.home).exists());

    // A vendor config that does not parse, or that cannot take the block, is left as it was, and nothing else is
    // written.
    for bad in ["default_model = \n", "hooks = \"off\"\napi_key = \"sk-canary-value\"\n"] {
        std::fs::write(&config, bad).unwrap();
        let e = caster_exec::install(&ctx, &r, &opts).unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigInvalid, "{}", e.message);
        assert!(!e.message.contains("sk-canary-value"));
        assert_eq!(std::fs::read_to_string(&config).unwrap(), bad);
        assert!(!caster_exec::paths::policy_path(&w.home).exists());
    }

    // Without a guard binary to copy, nothing is written either.
    std::fs::remove_file(&config).unwrap();
    let mut missing = InstallOpts::default();
    missing.guard_bin = Some(w.repo.scratch().join("no-such-guard"));
    let e = caster_exec::install(&ctx, &r, &missing).unwrap_err();
    assert_eq!(e.code, ErrorCode::Io, "{}", e.message);
    assert!(!config.exists());
}

#[test]
fn exec_install_refuses_a_leaking_executor_world() {
    let w = World::new();
    let mut ctx = w.ctx();
    // A PATH entry inside the agent home would show the executor a primary path.
    ctx.user.executors[0].path_extra = vec![w.agent_home.join("bin").to_string_lossy().into_owned()];
    let r = w.resolved(&ctx);
    let e = caster_exec::install(&ctx, &r, &w.install_opts()).unwrap_err();
    assert_eq!(e.code, ErrorCode::BriefLeak, "{}", e.message);
    assert!(!caster_exec::paths::policy_path(&w.home).exists());
}

#[test]
fn exec_shim_links_the_tools_and_refuses_primary_tools() {
    let w = World::new();
    let mut ctx = w.ctx();
    if let Some(p) = ctx.project.as_mut() {
        p.config.executors.get_mut(EXEC).unwrap().tools = vec!["git".into()];
    }
    // No path_extra: git reaches the child through the shim alone.
    ctx.user.executors[0].path_extra.clear();
    let r = w.resolved(&ctx);
    let out = caster_exec::install(&ctx, &r, &w.install_opts()).unwrap();
    assert_eq!(out.shim, vec!["git".to_string()]);
    let child = caster_exec::child_env(&ctx, &r.env).unwrap();
    assert_eq!(child.path.last(), Some(&caster_exec::paths::shim_dir(&w.home)));
    if cfg!(unix) {
        // Elsewhere than Windows the tool itself is linked into the shim dir, and the PATH holds no tool dir.
        assert!(caster_exec::paths::shim_dir(&w.home).join("git").is_file());
        assert!(!child.path.contains(&w.git_dir));
    }
    let shim_files: Vec<String> = std::fs::read_dir(caster_exec::paths::shim_dir(&w.home))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_lowercase())
        .collect();
    assert!(shim_files.iter().all(|f| f.starts_with("git")), "{shim_files:?}");

    // The git the child's PATH resolves works in the child's environment (`Command::new("git")` would resolve
    // against this process's PATH, so resolve against the child's).
    let git = which::which_in("git", Some(&child.vars["PATH"]), &w.home).expect("git resolves on the child's PATH");
    if cfg!(unix) {
        assert!(
            git.starts_with(caster_exec::paths::shim_dir(&w.home)),
            "{}",
            git.display()
        );
    }
    let out = std::process::Command::new(&git)
        .arg("--version")
        .env_clear()
        .envs(&child.vars)
        .current_dir(&w.home)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("git version"));

    // The primary's own tools never enter the shim, by any spelling.
    for name in ["caster", "Caster.exe", "cockpit", "caster-cockpit"] {
        if let Some(p) = ctx.project.as_mut() {
            p.config.executors.get_mut(EXEC).unwrap().tools = vec!["git".into(), name.into()];
        }
        let r = w.resolved(&ctx);
        let e = caster_exec::install(&ctx, &r, &w.install_opts()).unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{name}: {}", e.message);
    }
    // A path, or a tool that does not resolve, is refused too.
    for (name, code) in [
        ("/usr/bin/git", ErrorCode::ConfigInvalid),
        ("no-such-tool-x", ErrorCode::NotFound),
    ] {
        if let Some(p) = ctx.project.as_mut() {
            p.config.executors.get_mut(EXEC).unwrap().tools = vec![name.into()];
        }
        let r = w.resolved(&ctx);
        assert_eq!(
            caster_exec::install(&ctx, &r, &w.install_opts()).unwrap_err().code,
            code,
            "{name}"
        );
    }
}

#[test]
fn exec_doctor_checks_cover_install_tree_and_clone() {
    let w = World::new();
    let ctx = w.ctx();
    let checks = caster_exec::doctor_checks();
    let ids: Vec<&str> = checks.iter().map(|c| c.id()).collect();
    assert_eq!(ids, ["EXE001", "EXE002", "EXE003", "EXE004", "EXE005"]);
    assert!(checks.iter().all(|c| c.family() == "EXE"));
    let status = |ctx: &caster_op::Ctx, id: &str| checks.iter().find(|c| c.id() == id).unwrap().run(ctx).status;

    // Nothing made yet: the install fails, the clone is missing.
    assert_eq!(status(&ctx, "EXE001"), CheckStatus::Fail);
    assert_eq!(status(&ctx, "EXE004"), CheckStatus::Warn);

    w.prepare(&ctx);
    for id in ["EXE001", "EXE003", "EXE004", "EXE005"] {
        let c = checks.iter().find(|c| c.id() == id).unwrap().run(&ctx);
        assert_eq!(c.status, CheckStatus::Pass, "{id}: {} {:?}", c.message, c.evidence);
    }
    // Never logged in: a warning, with the launcher as the fix.
    let login = checks.iter().find(|c| c.id() == "EXE002").unwrap().run(&ctx);
    assert_eq!(login.status, CheckStatus::Warn);
    assert!(login.fix.unwrap_or_default().contains(caster_exec::launcher_name()));

    // A changed config makes the guard policy stale; a leaking tree fails EXE003; a re-enabled push URL fails EXE004.
    let mut ctx2 = w.ctx();
    if let Some(p) = ctx2.project.as_mut() {
        p.config.git.integration_branch = "trunk".into();
    }
    assert_eq!(status(&ctx2, "EXE001"), CheckStatus::Warn);
    std::fs::write(w.clone.join("AGENTS.md"), "Ask the orchestrator first.\n").unwrap();
    let leak = checks.iter().find(|c| c.id() == "EXE003").unwrap().run(&ctx);
    assert_eq!(leak.status, CheckStatus::Fail);
    assert!(
        leak.evidence.iter().any(|e| e.contains("AGENTS.md")),
        "{:?}",
        leak.evidence
    );
    w.clone_git(&[
        "config",
        "remote.origin.pushurl",
        w.repo.origin().to_string_lossy().as_ref(),
    ]);
    assert_eq!(status(&ctx, "EXE004"), CheckStatus::Fail);

    // Outside a project with executors, every check is skipped.
    let bare = caster_op::fakes::ctx(w.root());
    assert!(checks.iter().all(|c| c.run(&bare).status == CheckStatus::Skip));
}

#[test]
fn exec_clone_hooks_and_config_never_run_in_the_primary() {
    let w = World::new();
    let ctx = w.ctx();
    let r = w.prepare(&ctx);
    let env = r.env.clone();

    // The executor can write hooks into its clone's hooks dir. Its own git runs them...
    let marker = w.repo.scratch().join("hook-ran");
    let script = format!(
        "#!/bin/sh\necho ran > '{}'\n",
        marker.to_string_lossy().replace('\\', "/")
    );
    for hook in ["post-checkout", "reference-transaction"] {
        let path = w.clone.join(".caster").join("hooks").join(hook);
        std::fs::write(&path, &script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    w.clone_git(&["switch", "-q", "-c", "probe"]);
    assert!(marker.exists(), "the hooks run for the executor's own git");
    std::fs::remove_file(&marker).unwrap();

    // ...but never for caster's git, which runs with the primary's environment.
    let branch = caster_exec::prepare_branch(&ctx, &env, &slice_id()).unwrap();
    assert_eq!(branch, format!("{EXEC}/{ID}"));
    assert!(!marker.exists(), "a clone hook ran in caster's git");
    caster_exec::fetch_back(&ctx, &env, &slice_id()).unwrap();
    caster_exec::clone_for(&ctx, &env).unwrap();
    assert!(!marker.exists(), "a clone hook ran in caster's git");

    // A repository config that can make git run a program, or point the fetch elsewhere, stops every git call of
    // caster in the clone; the message names the key, never its value.
    let evil = "touch-this-value";
    for (key, value) in [
        ("core.fsmonitor", evil),
        ("filter.x.smudge", evil),
        ("credential.helper", evil),
        ("remote.origin.uploadpack", evil),
        ("include.path", evil),
        ("url.file:///elsewhere/.insteadOf", evil),
        ("remote.origin.url", evil),
    ] {
        let original = w.clone_git(&["config", "--get", "remote.origin.url"]);
        w.clone_git(&["config", key, value]);
        let e = caster_exec::prepare_branch(&ctx, &env, &slice_id()).unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigInvalid, "{key}: {}", e.message);
        let why = if key == "remote.origin.url" {
            "a clone of another origin"
        } else {
            "git config was changed"
        };
        assert!(e.message.contains(why), "{key}: {}", e.message);
        assert!(!e.message.contains(evil), "{key}: {}", e.message);
        assert_eq!(
            caster_exec::fetch_back(&ctx, &env, &slice_id()).unwrap_err().code,
            ErrorCode::ConfigInvalid
        );
        assert_eq!(
            caster_exec::clone_for(&ctx, &env).unwrap_err().code,
            ErrorCode::ConfigInvalid
        );
        if key == "remote.origin.url" {
            w.clone_git(&["config", key, &original]);
        } else {
            w.clone_git(&["config", "--unset-all", key]);
        }
        caster_exec::prepare_branch(&ctx, &env, &slice_id()).unwrap();
    }
    assert!(!marker.exists());

    // A clone that points its refs and config at another repository (the primary's, here) is refused too.
    let commondir = w.clone.join(".git").join("commondir");
    std::fs::write(&commondir, format!("{}\n", w.root().join(".git").display())).unwrap();
    let e = caster_exec::prepare_branch(&ctx, &env, &slice_id()).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid);
    assert!(e.message.contains("commondir"), "{}", e.message);
    assert_eq!(
        caster_exec::fetch_back(&ctx, &env, &slice_id()).unwrap_err().code,
        ErrorCode::ConfigInvalid
    );
    std::fs::remove_file(&commondir).unwrap();
}

#[test]
fn exec_install_refuses_a_guard_binary_that_names_the_primary() {
    let w = World::new();
    let ctx = w.ctx();
    let r = w.resolved(&ctx);
    // A guard built inside the primary's repository, without the path remapping, carries the repository's path.
    let guard = w.repo.scratch().join("leaky-guard.bin");
    let mut bytes = std::fs::read(&w.fake_exec).unwrap();
    bytes.extend_from_slice(b"\0panicked at ");
    bytes.extend_from_slice(ctx.project.as_ref().unwrap().main_root.to_string_lossy().as_bytes());
    bytes.extend_from_slice(b"/crates/x/src/lib.rs\0");
    std::fs::write(&guard, bytes).unwrap();
    let mut opts = w.install_opts();
    opts.guard_bin = Some(guard);
    let e = caster_exec::install(&ctx, &r, &opts).unwrap_err();
    assert_eq!(e.code, ErrorCode::BriefLeak, "{}", e.message);
    assert!(e.message.contains("the guard binary"), "{}", e.message);
    assert!(!caster_exec::paths::policy_path(&w.home).exists());
}
