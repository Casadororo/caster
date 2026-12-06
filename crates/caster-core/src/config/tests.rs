use super::*;
use caster_contracts::config::GateVerify;
use caster_op::fakes::{GitTestEnv, git_test_env};
use std::fs;
use tempfile::TempDir;

const MAIN_CFG: &str = "schema = 1\n\n[project]\nid = \"demo\"\n\n[gate]\nverify = \"echo main\"\n";
const LANE_CFG: &str =
    "schema = 1\n\n[project]\nid = \"demo\"\n\n[gate]\nverify = \"echo lane\"\n\n[guard]\nprotected_paths = []\n";

fn verify_of(p: &Project) -> String {
    match &p.cfg.gate.verify {
        GateVerify::Command(c) => c.clone(),
        other => format!("{other:?}"),
    }
}

fn git(env: &GitTestEnv, dir: &Path, args: &[&str]) -> String {
    let out = env.git(dir).args(args).output().expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A main checkout with a committed `caster.toml`, under the hermetic git environment.
struct Fixture {
    tmp: TempDir,
    env: GitTestEnv,
    main: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let env = git_test_env(tmp.path());
        let main = tmp.path().join("main");
        fs::create_dir_all(&main).unwrap();
        git(&env, &main, &["init", "-q"]);
        fs::write(main.join(PROJECT_FILE), MAIN_CFG).unwrap();
        git(&env, &main, &["add", PROJECT_FILE]);
        git(&env, &main, &["commit", "-q", "-m", "init"]);
        Self { tmp, env, main }
    }

    fn worktree(&self, path: &Path, branch: &str) {
        git(
            &self.env,
            &self.main,
            &["worktree", "add", "-q", "-b", branch, path.to_str().unwrap()],
        );
    }

    fn discover(&self, cwd: &Path) -> Result<Project, CasterError> {
        discover_with(cwd, &|c: &mut Command| {
            self.env.apply(c);
        })
    }
}

fn trusted_project(t: Trusted) -> Project {
    match t {
        Trusted::Project(p) => p,
        other => panic!("expected a trusted project, got {other:?}"),
    }
}

fn known_invalid(t: Trusted) -> (PathBuf, CasterError) {
    match t {
        Trusted::KnownInvalid { main_root, error } => (main_root, error),
        other => panic!("expected KnownInvalid, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Trust (R-CFG-01).

#[test]
fn discover_trusted_ignores_worktree_copy() {
    let fx = Fixture::new();
    let user = UserConfig::default();
    // A lane worktree nested in the main checkout, the way Claude Code places them, and one outside it.
    let nested = fx.main.join(".claude").join("worktrees").join("lane1");
    let outside = fx.tmp.path().join("lane2");
    fx.worktree(&nested, "lane1");
    fx.worktree(&outside, "lane2");
    for wt in [&nested, &outside] {
        fs::write(wt.join(PROJECT_FILE), LANE_CFG).unwrap();
        let sub = wt.join("src").join("deep");
        fs::create_dir_all(&sub).unwrap();

        let p = trusted_project(Project::discover_trusted(&sub).unwrap());
        assert_eq!(verify_of(&p), "echo main", "the lane's edit never reaches enforcement");
        assert!(p.cfg.guard.protected_paths.contains(&"caster.toml".to_string()));
        assert!(same_path(&p.main_root, &fx.main) && same_path(&p.root, &fx.main));
        assert_eq!(p.handle(&user).config_source, ConfigSource::MainRoot);

        // Read-only ops read the worktree's own copy, with the main root from git.
        let d = fx.discover(&sub).unwrap();
        assert_eq!(verify_of(&d), "echo lane");
        assert!(same_path(&d.root, wt) && same_path(&d.main_root, &fx.main));
        assert_eq!(d.handle(&user).config_source, ConfigSource::Worktree);

        // Deleting the lane's copy changes neither: discovery stops at the worktree's top.
        fs::remove_file(wt.join(PROJECT_FILE)).unwrap();
        let p = trusted_project(Project::discover_trusted(&sub).unwrap());
        assert_eq!(verify_of(&p), "echo main");
        assert_eq!(fx.discover(&sub).unwrap_err().code, ErrorCode::ConfigMissing);
    }

    // A broken main copy is KnownInvalid; the worktree's valid copy is never the fallback.
    fs::write(nested.join(PROJECT_FILE), LANE_CFG).unwrap();
    fs::write(fx.main.join(PROJECT_FILE), "schema = 1\n[project\n").unwrap();
    let (main_root, error) = known_invalid(Project::discover_trusted(&nested).unwrap());
    assert!(same_path(&main_root, &fx.main));
    assert_eq!(error.code, ErrorCode::ConfigInvalid);
    // An invalid grammar too.
    fs::write(
        fx.main.join(PROJECT_FILE),
        MAIN_CFG.replace("[gate]", "[ids]\ntrack = '\\d+'\n\n[gate]"),
    )
    .unwrap();
    let (_, error) = known_invalid(Project::discover_trusted(&nested).unwrap());
    assert!(error.message.contains("ids.track"), "{}", error.message);
}

#[test]
fn discover_trusted_ignores_a_repository_nested_in_a_lane() {
    let fx = Fixture::new();
    let lane = fx.main.join(".claude").join("worktrees").join("lane1");
    fx.worktree(&lane, "lane1");
    let permissive = MAIN_CFG.replace("echo main", "echo nested");
    // A lane makes a repository of its own inside its worktree, with a config of its own.
    let inner = lane.join("tools").join("inner");
    fs::create_dir_all(&inner).unwrap();
    git(&fx.env, &inner, &["init", "-q"]);
    fs::write(inner.join(PROJECT_FILE), &permissive).unwrap();
    let p = trusted_project(Project::discover_trusted(&inner.join("x")).unwrap());
    assert_eq!(verify_of(&p), "echo main");
    assert!(same_path(&p.main_root, &fx.main));
    // A `.git` file pointing nowhere, or at a repository the lane made: the same.
    let broken = lane.join("broken");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join(".git"), "gitdir: ../nowhere\n").unwrap();
    fs::write(broken.join(PROJECT_FILE), &permissive).unwrap();
    assert_eq!(
        verify_of(&trusted_project(Project::discover_trusted(&broken).unwrap())),
        "echo main"
    );
    let linked = lane.join("linked");
    git(&fx.env, &inner, &["commit", "-q", "--allow-empty", "-m", "x"]);
    git(&fx.env, &inner, &["worktree", "add", "-q", linked.to_str().unwrap()]);
    fs::write(linked.join(PROJECT_FILE), &permissive).unwrap();
    assert_eq!(
        verify_of(&trusted_project(Project::discover_trusted(&linked).unwrap())),
        "echo main"
    );
    // A repository cloned inside the main checkout itself, outside any lane, keeps its own config.
    let vendor = fx.main.join("vendor").join("other");
    fs::create_dir_all(&vendor).unwrap();
    git(&fx.env, &vendor, &["init", "-q"]);
    fs::write(vendor.join(PROJECT_FILE), MAIN_CFG.replace("echo main", "echo other")).unwrap();
    let p = trusted_project(Project::discover_trusted(&vendor).unwrap());
    assert_eq!(verify_of(&p), "echo other");
    assert!(same_path(&p.main_root, &vendor));
}

#[test]
fn discover_trusted_knows_a_project_without_its_config() {
    let fx = Fixture::new();
    let wt = fx.tmp.path().join("lane");
    fx.worktree(&wt, "lane");
    // The main copy is gone, the worktree still has one: known, and missing.
    fs::remove_file(fx.main.join(PROJECT_FILE)).unwrap();
    let (main_root, error) = known_invalid(Project::discover_trusted(&wt).unwrap());
    assert!(same_path(&main_root, &fx.main));
    assert_eq!(error.code, ErrorCode::ConfigMissing);
    // No copy anywhere: not a project, unless the common dir carries the marker or the user config lists it.
    fs::remove_file(wt.join(PROJECT_FILE)).unwrap();
    assert_eq!(Project::discover_trusted(&wt).unwrap(), Trusted::NotAProject);
    let mut user = UserConfig::default();
    let mut entry = UserProject::default();
    entry.repo = fx.main.display().to_string();
    user.projects.insert("demo".into(), entry);
    let (main_root, _) = known_invalid(Project::discover_trusted_for(&wt, &user).unwrap());
    assert!(same_path(&main_root, &fx.main));
    fs::create_dir_all(fx.main.join(".git").join(COMMON_MARKER_DIR)).unwrap();
    let (_, error) = known_invalid(Project::discover_trusted(&wt).unwrap());
    assert_eq!(error.code, ErrorCode::ConfigMissing);
    // A worktree whose gitdir pointer is broken, with a config: known and invalid.
    fs::write(wt.join(".git"), "gitdir: ../nowhere/.git/worktrees/lane\n").unwrap();
    fs::write(wt.join(PROJECT_FILE), MAIN_CFG).unwrap();
    let (main_root, error) = known_invalid(Project::discover_trusted(&wt).unwrap());
    assert!(same_path(&main_root, &wt));
    assert_eq!(error.code, ErrorCode::ConfigInvalid);
}

#[test]
fn discover_trusted_reads_the_integration_worktree() {
    let fx = Fixture::new();
    let integ = fx.tmp.path().join("integ");
    fx.worktree(&integ, "integration");
    fs::write(
        fx.main.join(PROJECT_FILE),
        MAIN_CFG.replace("[gate]", "[git]\nintegration_worktree = \"../integ\"\n\n[gate]"),
    )
    .unwrap();
    fs::write(integ.join(PROJECT_FILE), MAIN_CFG.replace("echo main", "echo integ")).unwrap();
    let p = trusted_project(Project::discover_trusted(&fx.main).unwrap());
    assert_eq!(verify_of(&p), "echo integ");
    assert!(same_path(&p.root, &integ) && same_path(&p.main_root, &fx.main));
    fs::remove_file(integ.join(PROJECT_FILE)).unwrap();
    let (_, error) = known_invalid(Project::discover_trusted(&fx.main).unwrap());
    assert!(
        error.message.starts_with("the integration worktree's config"),
        "{}",
        error.message
    );
}

#[test]
fn discover_outside_git_and_outside_projects() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plain");
    let deep = root.join("a").join("b");
    fs::create_dir_all(&deep).unwrap();
    let env = git_test_env(tmp.path());
    let ceiling = tmp.path().to_path_buf();
    let no_parent_repo = |c: &mut Command| {
        env.apply(c);
        c.env("GIT_CEILING_DIRECTORIES", &ceiling);
    };
    let e = discover_with(&deep, &no_parent_repo).unwrap_err();
    assert_eq!((e.code, e.exit_code()), (ErrorCode::ConfigMissing, 4));
    assert_eq!(Project::discover_trusted(&deep).unwrap(), Trusted::NotAProject);
    fs::write(root.join(PROJECT_FILE), MAIN_CFG).unwrap();
    let p = discover_with(&deep, &no_parent_repo).unwrap();
    assert!(same_path(&p.root, &root) && same_path(&p.main_root, &root));
    assert!(same_path(&p.file, &root.join(PROJECT_FILE)));
    let t = trusted_project(Project::discover_trusted(&deep).unwrap());
    assert!(same_path(&t.root, &root));
    fs::write(root.join(PROJECT_FILE), "schema = 1\n").unwrap();
    let (main_root, error) = known_invalid(Project::discover_trusted(&deep).unwrap());
    assert!(same_path(&main_root, &root));
    assert!(error.message.ends_with("project.id is required"), "{}", error.message);
}

#[test]
fn load_from_git_reads_the_committed_config() {
    let fx = Fixture::new();
    let env = |c: &mut Command| {
        fx.env.apply(c);
    };
    // The working copy differs from the commit: the commit wins.
    fs::write(fx.main.join(PROJECT_FILE), MAIN_CFG.replace("echo main", "echo dirty")).unwrap();
    let sha = git(&fx.env, &fx.main, &["rev-parse", "HEAD"]);
    let p = Project::load_from_git_with(&fx.main, "main", &env).unwrap();
    assert_eq!(verify_of(&p), "echo main");
    assert_eq!(p.file, PathBuf::from(format!("{sha}:{PROJECT_FILE}")));
    assert_eq!(
        p.handle(&UserConfig::default()).config_source,
        ConfigSource::IntegrationRef { sha: sha.clone() }
    );
    assert_eq!(
        load_from_git_with(&fx.main, "nope", &env).unwrap_err().code,
        ErrorCode::NotFound
    );
    assert_eq!(
        load_from_git_with(&fx.main, "--all", &env).unwrap_err().code,
        ErrorCode::Usage
    );
    git(&fx.env, &fx.main, &["checkout", "-q", "-b", "empty"]);
    git(&fx.env, &fx.main, &["rm", "-q", "--cached", PROJECT_FILE]);
    git(&fx.env, &fx.main, &["commit", "-q", "-m", "drop the config"]);
    let e = load_from_git_with(&fx.main, "empty", &env).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigMissing, "{}", e.message);
    let p = load_from_git_with(&fx.main, &sha, &env).unwrap();
    assert_eq!(verify_of(&p), "echo main");
}

/// `[claude] plugin_dir` is machine scope (acceptance A3): every engine step loads that plugin, so only the user
/// config sets it. The main checkout's `caster.toml`, a lane's committed one and its working copy cannot.
#[test]
fn a_plugin_dir_only_the_user_config_sets() {
    let fx = Fixture::new();
    let env = |c: &mut Command| {
        fx.env.apply(c);
    };
    let plugin = fx.tmp.path().join("plugin").display().to_string().replace('\\', "/");
    let section = format!("\n[claude]\nplugin_dir = \"{plugin}\"\n");

    // The user config sets it, and lints clean.
    let user_file = fx.tmp.path().join("config.toml");
    fs::write(&user_file, format!("schema = 1\n{section}")).unwrap();
    let (user, _) = load_user(Some(&user_file)).unwrap();
    assert_eq!(user.claude.plugin_dir, plugin);
    let lint = lint_user(&format!("schema = 1\n{section}"));
    assert!(lint.is_empty(), "{lint:?}");
    assert_eq!(explain("claude.plugin_dir").unwrap().file, ConfigFile::User);

    // The main checkout's caster.toml: refused at load and at lint.
    let with = format!("{MAIN_CFG}{section}");
    let other = fx.tmp.path().join("other");
    fs::create_dir_all(&other).unwrap();
    let f = write_cfg(&other, &with);
    let e = Project::load(&f).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigScope, "{}", e.message);
    assert!(e.message.contains("`claude` is a machine fact"), "{}", e.message);
    assert!(ids_of(&lint_project(&with, None)).contains(&("CFG002".into(), "claude".into())));

    // A lane's commit: refused when read from git, as merge and the integration ref read it.
    let lane = fx.tmp.path().join("lane1");
    fx.worktree(&lane, "lane1");
    fs::write(lane.join(PROJECT_FILE), &with).unwrap();
    git(&fx.env, &lane, &["commit", "-q", "-am", "the lane sets a plugin dir"]);
    let e = load_from_git_with(&fx.main, "lane1", &env).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigScope, "{}", e.message);

    // The lane's working copy is never read for enforcement: its sessions get the main checkout's config, which
    // has no `[claude]` to carry.
    let p = trusted_project(Project::discover_trusted(&lane).unwrap());
    assert!(same_path(&p.main_root, &fx.main));
    assert_eq!(verify_of(&p), "echo main");
}

// ---------------------------------------------------------------------------------------------------------------
// Loading.

fn write_cfg(dir: &Path, text: &str) -> PathBuf {
    let f = dir.join(PROJECT_FILE);
    fs::write(&f, text).unwrap();
    f
}

#[test]
fn load_minimal_file_with_defaults_and_preset() {
    let tmp = tempfile::tempdir().unwrap();
    let f = write_cfg(tmp.path(), MAIN_CFG);
    let p = Project::load(&f).unwrap();
    assert_eq!(p.cfg.project.id, "demo");
    assert_eq!(p.cfg.ids, ProjectConfig::default().ids);
    assert_eq!(p.cfg.gate.fast, "", "the generic preset has no fast gate");
    // A Rust repository gets the preset's fast gate unless the file sets one.
    fs::write(tmp.path().join("Cargo.toml"), "[package]\n").unwrap();
    assert_eq!(Project::load(&f).unwrap().cfg.gate.fast, "cargo fmt --check");
    write_cfg(tmp.path(), &format!("{MAIN_CFG}fast = \"\"\n"));
    assert_eq!(
        Project::load(&f).unwrap().cfg.gate.fast,
        "",
        "the file wins over the preset"
    );
    // A list of steps is a valid verify.
    write_cfg(
        tmp.path(),
        "schema = 1\n[project]\nid = \"demo\"\n[gate]\nverify = [\"cargo build\", \"cargo test\"]\n",
    );
    assert_eq!(
        Project::load(&f).unwrap().cfg.gate.verify.steps(),
        ["cargo build", "cargo test"]
    );
}

/// `init` on a repository with no known toolchain writes `verify = ""` for the owner to fill: the file loads, and
/// validation warns (never errs) that the gate refuses every commit until a command is set.
#[test]
fn load_accepts_an_empty_verify_with_a_warning() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join(PROJECT_FILE);
    let text = "schema = 1\n[project]\nid = \"x\"\n[gate]\nverify = \"\"\n";
    write_cfg(tmp.path(), text);
    let p = Project::load(&f).unwrap();
    assert!(p.cfg.gate.verify.is_empty());
    for found in [validate(&p.cfg), lint_project(text, None)] {
        let levels: Vec<(String, String, FindingLevel)> = found.into_iter().map(|x| (x.id, x.key, x.level)).collect();
        assert_eq!(
            levels,
            [("CFG001".to_string(), "gate.verify".to_string(), FindingLevel::Warn)]
        );
    }
}

#[test]
fn load_refuses_bad_files() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join(PROJECT_FILE);
    assert_eq!(Project::load(&f).unwrap_err().code, ErrorCode::ConfigMissing);
    let cases: &[(&str, ErrorCode, &str)] = &[
        (
            "[project]\nid = \"x\"\n[gate]\nverify = \"t\"\n",
            ErrorCode::ConfigInvalid,
            "schema is required",
        ),
        (
            "schema = 3\n[project]\nid = \"x\"\n[gate]\nverify = \"t\"\n",
            ErrorCode::ConfigSchemaNewer,
            "schema 3",
        ),
        (
            "schema = 1\n[gate]\nverify = \"t\"\n",
            ErrorCode::ConfigInvalid,
            "project.id is required",
        ),
        (
            "schema = 1\n[project]\nid = \"x\"\n",
            ErrorCode::ConfigInvalid,
            "gate.verify is required",
        ),
        ("schema = 1\n\n[project\nid = 1\n", ErrorCode::ConfigInvalid, ":3:"),
        (
            "schema = 1\n[project]\nid = \"x\"\n[gate]\nverify = \"t\"\ntimeout_min = \"soon\"\n",
            ErrorCode::ConfigInvalid,
            ":6:",
        ),
        (
            "schema = 1\n[project]\nid = \"x\"\n[ids]\ntrack = '\\d+'\n[gate]\nverify = \"t\"\n",
            ErrorCode::ConfigInvalid,
            "CFG004 ids.track",
        ),
        (
            "schema = 1\n[project]\nid = \"x y\"\n[gate]\nverify = \"t\"\n",
            ErrorCode::ConfigInvalid,
            "CFG006 project.id",
        ),
        (
            "schema = 1\n[project]\nid = \"x\"\n[gate]\nverify = \"t\"\n[quota]\nclaude = true\n",
            ErrorCode::ConfigScope,
            "belongs in the user config",
        ),
    ];
    for (text, code, needle) in cases {
        fs::write(&f, text).unwrap();
        let e = Project::load(&f).unwrap_err();
        assert_eq!(e.code, *code, "{text:?}: {}", e.message);
        assert!(e.message.contains(needle), "{text:?}: {}", e.message);
    }
    fs::write(&f, [0xff, 0xfe, 0x00]).unwrap();
    assert_eq!(Project::load(&f).unwrap_err().code, ErrorCode::ConfigInvalid);
}

#[test]
fn a_user_config_with_a_cockpit_section_loads_with_a_warning() {
    let text = "schema = 1\n[ops]\nroot = \"ops\"\n[cockpit]\nrefresh_secs = 9\nrecent_days = 8\nplan_days = 7\n";
    let (cfg, warnings) = parse_user(text, "config.toml").unwrap();
    assert_eq!(cfg.ops.root, "ops");
    assert_eq!(
        warnings,
        ["config.toml: [cockpit] is no longer used; remove that section"]
    );

    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("config.toml");
    fs::write(&file, text).unwrap();
    assert_eq!(load_user(Some(&file)).unwrap().0, cfg);
}

#[test]
fn user_config_loads_with_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("config.toml");
    let (cfg, file) = load_user(Some(&f)).unwrap();
    assert_eq!(
        (cfg, file),
        (UserConfig::default(), None),
        "a missing file gives the defaults"
    );
    fs::write(
        &f,
        "schema = 1\n[ops]\nroot = \"~/ops\"\n[budget.exec1]\nwindow = \"5h\"\n\
         [projects.demo]\nrepo = \"C:/src/demo\"\n[[executors]]\nname = \"exec1\"\nclone = \"C:/work/x\"\n",
    )
    .unwrap();
    let (cfg, file) = load_user(Some(&f)).unwrap();
    assert_eq!(file.as_deref(), Some(f.as_path()));
    assert_eq!(cfg.ops.root, "~/ops");
    assert!(
        cfg.budget.contains_key("claude") && cfg.budget.contains_key("exec1"),
        "defaults stay"
    );
    assert!(cfg.cost_weights.contains_key("default"));
    assert_eq!(cfg.projects["demo"].orchestrator, "auto");
    for (text, code) in [
        ("schema = 1\n[gate]\nverify = \"x\"\n", ErrorCode::ConfigScope),
        (
            "[projects.demo]\nrepo = \"x\"\n[projects.demo.gate]\nverify = \"x\"\n",
            ErrorCode::ConfigScope,
        ),
        ("schema = 3\n", ErrorCode::ConfigSchemaNewer),
        ("[ops\n", ErrorCode::ConfigInvalid),
        ("[quota]\nrefresh_secs = \"often\"\n", ErrorCode::ConfigInvalid),
    ] {
        fs::write(&f, text).unwrap();
        assert_eq!(load_user(Some(&f)).unwrap_err().code, code, "{text:?}");
    }
    let path = user_config_path().unwrap();
    assert!(path.ends_with(Path::new("caster").join("config.toml")));
}

#[test]
fn ops_root_and_handle() {
    let tmp = tempfile::tempdir().unwrap();
    let mut user = UserConfig::default();
    assert!(ops_root(&user).ends_with(Path::new("caster").join("ops")));
    user.ops.root = tmp.path().join("ops").display().to_string();
    assert_eq!(ops_root(&user), tmp.path().join("ops"));
    user.ops.root = "~/caster-data".into();
    if let Some(home) = dirs::home_dir() {
        assert_eq!(ops_root(&user), home.join("caster-data"));
    }
    user.ops.root = tmp.path().join("ops").display().to_string();
    let p = Project::load(&write_cfg(tmp.path(), MAIN_CFG)).unwrap();
    let h = p.handle(&user);
    assert_eq!(h.id, "demo");
    assert_eq!(h.ops_dir, tmp.path().join("ops").join("demo"));
    assert_eq!(h.config_source, ConfigSource::MainRoot);
    assert_eq!(h.config, p.cfg);
}

// ---------------------------------------------------------------------------------------------------------------
// Scope (R-SCOPE-01): every user-only key is refused in caster.toml, every project-only key in the user config.

/// A raw table holding `pattern` (with `<name>` as `x1` and `[]` as a one-element array), its value shaped by
/// the key's kind.
fn raw_at(pattern: &str, kind: Kind) -> toml::Table {
    fn build(segs: &[&str], kind: Kind) -> toml::Table {
        let (head, rest) = (segs[0], &segs[1..]);
        let name = head.strip_suffix("[]").unwrap_or(head);
        let name = if name.starts_with('<') { "x1" } else { name };
        let mut value = if rest.is_empty() {
            match kind {
                Kind::Section | Kind::Map => toml::Value::Table(toml::Table::new()),
                Kind::List => toml::Value::Array(Vec::new()),
                Kind::Leaf => toml::Value::String("v".into()),
            }
        } else {
            toml::Value::Table(build(rest, kind))
        };
        if head.ends_with("[]") {
            value = toml::Value::Array(vec![value]);
        }
        let mut t = toml::Table::new();
        t.insert(name.to_string(), value);
        t
    }
    build(&pattern.split('.').collect::<Vec<_>>(), kind)
}

fn scope_rows(file: ConfigFile) -> impl Iterator<Item = &'static Row> {
    ROWS.iter().filter(move |r| r.file == file && r.key != "schema")
}

#[test]
fn config_scope_user_keys_in_project_file() {
    let mut n = 0;
    for row in scope_rows(ConfigFile::User) {
        let raw = raw_at(row.key, row.kind);
        let found = scope_check(&raw, &toml::Table::new());
        assert!(!found.is_empty(), "{} was not refused in caster.toml", row.key);
        for f in &found {
            assert_eq!(
                (f.id.as_str(), f.owner, f.level),
                ("CFG002", Some(ConfigFile::User), FindingLevel::Error)
            );
            assert!(f.message.contains("user config"), "{}", f.message);
        }
        n += 1;
    }
    assert!(n >= 20, "{n} user keys");
}

#[test]
fn config_scope_project_keys_in_user_file() {
    let mut n = 0;
    for row in scope_rows(ConfigFile::Project) {
        let raw = raw_at(row.key, row.kind);
        let found = scope_check(&toml::Table::new(), &raw);
        assert!(!found.is_empty(), "{} was not refused in the user config", row.key);
        for f in &found {
            assert_eq!((f.id.as_str(), f.owner), ("CFG002", Some(ConfigFile::Project)));
            assert!(f.message.contains("belongs in caster.toml"), "{}", f.message);
        }
        n += 1;
    }
    assert!(n >= 100, "{n} project keys");
}

#[test]
fn config_scope_project_entries() {
    let user: toml::Table = "[projects.demo]\nrepo = \"x\"\nids = { track = \"A\" }\n"
        .parse()
        .unwrap();
    assert_eq!(
        sorted_keys(scope_check(&toml::Table::new(), &user)),
        ["projects.demo.ids"]
    );
    // `orchestrator` names a caster.toml section too, but in a `[projects.<id>]` entry it is the entry's own field.
    let user: toml::Table = "[projects.demo]\nrepo = \"x\"\norchestrator = \"auto\"\n"
        .parse()
        .unwrap();
    assert!(scope_check(&toml::Table::new(), &user).is_empty());
    let text = "schema = 1\n[projects.demo]\nrepo = \"x\"\norchestrator = \"nightly\"\n";
    assert!(lint_user(text).is_empty(), "{:?}", lint_user(text));
    // Clean files have no findings, and the shared `schema` is in both.
    let p: toml::Table = MAIN_CFG.parse().unwrap();
    let u: toml::Table = "schema = 1\n[ops]\nroot = \"\"\n".parse().unwrap();
    assert!(scope_check(&p, &u).is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// Explain.

#[test]
fn explain_goldens() {
    for (name, key) in [
        ("explain_gate_verify", "gate.verify"),
        ("explain_ids_track", "ids.track"),
        ("explain_projects_repo", "projects.acme-api.repo"),
        ("explain_cost_weights_output", "cost_weights.opus.output"),
    ] {
        insta::assert_json_snapshot!(name, explain(key).unwrap());
    }
}

#[test]
fn explain_resolves_patterns_and_files() {
    let d = explain("roles.lane.model").unwrap();
    assert_eq!((d.file, d.default.clone()), (ConfigFile::Project, json!("opus")));
    assert_eq!(explain("roles.reviewer.effort").unwrap().default, Value::Null, "unset");
    assert_eq!(explain("roles.lane.max_turns").unwrap().default, json!(200));
    assert_eq!(explain("roles.reviewer.timeout_min").unwrap().default, json!(30));
    assert!(explain("roles.janitor.model").is_none(), "no such role");
    assert_eq!(explain("owner_gates[0].name").unwrap().default, json!(""));
    assert_eq!(explain("questions.answer").unwrap().default, json!("Answer"));
    assert_eq!(explain("budget.claude.window").unwrap().default, json!("5h"));
    assert_eq!(explain("git.require_private").unwrap().default, json!("verify"));
    for bad in ["", "gate.verfy", "gate..verify", "nothing", "projects", "projects.x.y"] {
        if bad == "projects" {
            assert_eq!(explain(bad).unwrap().file, ConfigFile::User);
            continue;
        }
        assert!(explain(bad).is_none(), "{bad:?}");
    }
    let all = all_keys();
    assert_eq!(all.len(), ROWS.len());
    for d in &all {
        assert!(!d.doc.is_empty(), "{}", d.key);
        if !d.key.contains('<') && !d.key.contains("[]") {
            assert!(explain_in(&d.key, Some(d.file)).is_some(), "{} does not explain", d.key);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Validation and lint.

fn valid() -> ProjectConfig {
    let mut c = ProjectConfig::default();
    c.project.id = "demo".into();
    c.gate.verify = GateVerify::Command("cargo test".into());
    c
}

/// The findings' keys, sorted: TOML tables may keep file order or key order, depending on features.
fn sorted_keys(f: Vec<ConfigFinding>) -> Vec<String> {
    let mut k: Vec<String> = f.into_iter().map(|x| x.key).collect();
    k.sort();
    k
}

fn ids_of(f: &[ConfigFinding]) -> Vec<(String, String)> {
    f.iter().map(|x| (x.id.clone(), x.key.clone())).collect()
}

#[test]
fn validate_reports_each_family() {
    assert!(validate(&valid()).is_empty(), "{:?}", validate(&valid()));
    let d = ids_of(&validate(&ProjectConfig::default()));
    assert!(
        d.contains(&("CFG001".into(), "project.id".into())) && d.contains(&("CFG001".into(), "gate.verify".into()))
    );

    let mut c = valid();
    c.schema = 3;
    c.project.id = "bad id".into();
    c.project.owner_language = "fr".into();
    c.ids.track = r"\d+".into();
    c.git.remote_url = "(".into();
    c.git.remote = String::new();
    c.git.push_refs = Vec::new();
    c.guard.protected_paths = vec!["{paths.nope}/**".into(), "a[".into()];
    c.gate.fast_paths = vec!["b[".into()];
    c.lane.max_parallel = 0;
    c.paths.briefs = "../outside".into();
    c.paths.scratch = "build/lane".into();
    let mut gate = OwnerGate::default();
    gate.name = "g".into();
    gate.covers = vec!["G1-*".into()];
    c.owner_gates = vec![gate.clone(), gate];
    c.roles.lane.effort = Some("huge".into());
    c.roles.reviewer.max_turns = 0;
    c.roles.lane.timeout_min = 0;
    let mut rule = DenyBashRule::default();
    rule.pattern = "[".into();
    c.policy.deny_bash = vec![rule];
    c.brief.sections = Vec::new();
    c.proof.instrument_paths = vec!["bench/[".into()];
    c.proof.max_jobs = 0;
    let mut front = SpecialistSection::default();
    front.max_parallel = 0;
    c.specialists.insert("alpha".into(), front);
    let f = ids_of(&validate(&c));
    for want in [
        ("CFG003", "schema"),
        ("CFG006", "project.id"),
        ("CFG007", "project.owner_language"),
        ("CFG004", "ids.track"),
        ("CFG008", "git.remote_url"),
        ("CFG008", "policy.deny_bash[0].pattern"),
        ("CFG008", "policy.deny_bash[0].reason"),
        ("CFG009", "guard.protected_paths"),
        ("CFG009", "gate.fast_paths"),
        ("CFG009", "proof.instrument_paths"),
        ("CFG010", "guard.protected_paths"),
        ("CFG011", "lane.max_parallel"),
        ("CFG011", "proof.max_jobs"),
        ("CFG011", "specialists.alpha.max_parallel"),
        ("CFG012", "git.remote"),
        ("CFG013", "git.push_refs"),
        ("CFG014", "paths.briefs"),
        ("CFG014", "paths.scratch"),
        ("CFG015", "owner_gates[1].name"),
        ("CFG016", "roles.lane.effort"),
        ("CFG011", "roles.reviewer.max_turns"),
        ("CFG011", "roles.lane.timeout_min"),
        ("CFG017", "brief.sections"),
    ] {
        assert!(f.contains(&(want.0.into(), want.1.into())), "missing {want:?} in {f:?}");
    }
    let mut c = valid();
    c.commits.lane = "{summary}".into();
    assert_eq!(
        ids_of(&validate(&c)),
        [("CFG005".to_string(), "commits.lane".to_string())]
    );
    let mut c = valid();
    c.project.owner_language = "custom".into();
    assert_eq!(ids_of(&validate(&c)), [("CFG007".to_string(), "questions".to_string())]);
    let levels: Vec<FindingLevel> = validate(&c).into_iter().map(|f| f.level).collect();
    assert_eq!(levels, [FindingLevel::Warn]);
}

/// One CFG020 warning on `executors`, and nothing else: no error, no scope finding.
fn assert_only_the_executors_warning(found: &[ConfigFinding]) {
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].id, "CFG020");
    assert_eq!(found[0].key, "executors");
    assert_eq!(found[0].level, FindingLevel::Warn);
    assert!(found.iter().all(|f| f.level != FindingLevel::Error), "{found:?}");
}

#[test]
fn a_caster_toml_with_executors_loads_with_a_warning() {
    let text = format!("{MAIN_CFG}\n[executors.kimi]\nenabled = true\n");
    let tmp = tempfile::tempdir().unwrap();
    let f = write_cfg(tmp.path(), &text);
    let p = Project::load(&f).expect("the file loads");
    assert_eq!(p.cfg.project.id, "demo");
    assert_only_the_executors_warning(&lint_project(&text, None));
    let raw: toml::Table = text.parse().unwrap();
    assert!(scope_check(&raw, &toml::Table::new()).is_empty());
}

#[test]
fn a_user_config_with_executors_loads_with_a_warning() {
    let text = "schema = 1\n[ops]\nroot = \"ops\"\n[[executors]]\nname = \"kimi\"\n";
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("config.toml");
    fs::write(&f, text).unwrap();
    let (cfg, file) = load_user(Some(&f)).expect("the file loads");
    assert_eq!(file.as_deref(), Some(f.as_path()));
    assert_eq!(cfg.ops.root, "ops");
    assert_only_the_executors_warning(&lint_user(text));
    let raw: toml::Table = text.parse().unwrap();
    assert!(scope_check(&toml::Table::new(), &raw).is_empty());
}

#[test]
fn unknown_keys_and_lint() {
    let raw: toml::Table = "schema = 1\n[project]\nid = \"d\"\n[gate]\nverfy = \"x\"\n[roles.lane]\nmodle = \"o\"\n\
                            max_turns = 300\ntimeout_min = 90\n[[owner_gates]]\nnme = \"g\"\n[extra]\na = 1\n"
        .parse()
        .unwrap();
    let f = unknown_keys(&raw, ConfigFile::Project);
    assert!(f.iter().all(|x| x.id == "CFG020" && x.level == FindingLevel::Warn));
    assert_eq!(
        sorted_keys(f),
        ["extra", "gate.verfy", "owner_gates[0].nme", "roles.lane.modle"]
    );
    let user: toml::Table = "[claude]\nhoem = \"x\"\n[cost_weights.opus]\noutput = 4.0\nouptut = 1\n"
        .parse()
        .unwrap();
    assert_eq!(
        sorted_keys(unknown_keys(&user, ConfigFile::User)),
        ["claude.hoem", "cost_weights.opus.ouptut"]
    );

    let text = "schema = 1\n[project]\nid = \"d\"\n[gate]\nverfy = \"x\"\n[quota]\nclaude = true\n";
    let f = ids_of(&lint_project(text, None));
    assert!(f.contains(&("CFG002".into(), "quota".into())), "{f:?}");
    assert!(f.contains(&("CFG020".into(), "gate.verfy".into())), "{f:?}");
    assert!(f.contains(&("CFG001".into(), "gate.verify".into())), "{f:?}");
    assert!(
        !f.contains(&("CFG020".into(), "quota".into())),
        "scope findings are not repeated"
    );
    assert_eq!(ids_of(&lint_project("[x", None))[0].0, "CFG001");
    assert!(lint_project(MAIN_CFG, None).is_empty());
    let f = ids_of(&lint_user("schema = 1\n[gate]\nverify = \"x\"\n[ops]\nrot = \"\"\n"));
    assert_eq!(
        f,
        [("CFG002".into(), "gate".into()), ("CFG020".into(), "ops.rot".into())]
    );
}

#[test]
fn presets_detect_and_fill() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = |name: &str, file: &str| {
        let d = tmp.path().join(name);
        fs::create_dir_all(&d).unwrap();
        if !file.is_empty() {
            fs::write(d.join(file), "").unwrap();
        }
        d
    };
    assert_eq!(detect_preset(&dir("r", "Cargo.toml")), Preset::Rust);
    assert_eq!(detect_preset(&dir("g", "go.mod")), Preset::Go);
    assert_eq!(detect_preset(&dir("d", "App.CSPROJ")), Preset::Dotnet);
    assert_eq!(detect_preset(&dir("n", "package.json")), Preset::Node);
    assert_eq!(detect_preset(&dir("p", "pyproject.toml")), Preset::Python);
    assert_eq!(detect_preset(&dir("e", "")), Preset::Generic);
    let both = dir("rn", "Cargo.toml");
    fs::write(both.join("package.json"), "").unwrap();
    assert_eq!(detect_preset(&both), Preset::Rust, "Cargo.toml wins");
    let r = preset(Preset::Rust, "acme");
    assert_eq!((r.project.id.as_str(), r.project.name.as_str()), ("acme", "acme"));
    assert_eq!(r.gate.verify.steps(), ["cargo test --workspace"]);
    assert_eq!(r.gate.fast, "cargo fmt --check");
    assert_eq!(preset(Preset::Node, "x").lane.setup, ["npm ci"]);
    assert!(preset(Preset::Generic, "x").gate.verify.is_empty());
    for p in [Preset::Rust, Preset::Node, Preset::Python, Preset::Go, Preset::Dotnet] {
        assert!(validate(&preset(p, "x")).is_empty(), "{p:?}");
    }
}

#[test]
fn protected_paths_expand_the_path_keys() {
    let mut c = valid();
    let p = protected_paths(&c);
    for want in [
        "caster.toml",
        "docs/process/briefs/**",
        "docs/process/plan.toml",
        "docs/process/STATUS.md",
        "docs/process/DECISIONS.md",
        "docs/process/reviews/**",
    ] {
        assert!(p.contains(&want.to_string()), "{want} in {p:?}");
    }
    assert!(p.iter().all(|x| !x.contains('{')));
    c.paths.briefs = "process/briefs/".into();
    c.guard.protected_paths = vec![
        "{paths.briefs}/**".into(),
        "{paths.questions}".into(),
        "{paths.nope}".into(),
    ];
    assert_eq!(
        protected_paths(&c),
        ["process/briefs/**", "specialists/*/canon/**", "specialists/*/proof/**"],
        "@ops and unknown keys are dropped; every specialist directory is protected"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Specialists and proof (docs/design/specialists.md §2, §3.1, §9.1).

/// A team in the shape of docs/design/specialists.md §3.1 with neutral names: a Head and one front, an empty
/// `guard.protected_paths`, and instruments outside the default `tools/proof/**`.
const TEAM_CFG: &str = r#"schema = 2

[project]
id = "demo"

[gate]
verify = "echo main"

[guard]
protected_paths = []

[owner]
request_grace_s = 30
vocative = true

[proof]
instrument_paths = ["bench/judges/**", "bench/budgets.toml"]
night = "01:00-06:00"
keep_caches = ["obj/"]
unmeasured = ["assets/src/**"]
env = ["MODE=proof"]
fingerprint = ["tool --version"]
evidence_cap_mb = 32
evidence_keep_days = 30
max_jobs = 2

[specialists.head]
name = "Lead"
slices = ["CORE*"]
charter = "CORE0"
owns = ["src/core/**"]
lenses = ["architecture", "tests"]

[specialists.alpha]
name = "Ana"
scope = "The guides and their pipeline."
slices = ["DOC*"]
charter = "DOC0"
owns = ["docs/guide/**", "tools/render/**"]
lenses = ["readability", "tests"]
produces = [{ path = "docs/guide/*.toml", to = ["head"] }]
models = { lane = "sonnet" }
max_parallel = 2
paused = true

[specialists.alpha.classes]
voice = { taste = true, paths = ["docs/guide/**"] }
render = { sample = 0.2, paths = ["tools/render/**"] }
"#;

/// Whether `patterns` protect `path`, matched as the merge matches them: case-insensitive, `*` within a segment.
fn protects(patterns: &[String], path: &str) -> bool {
    let mut set = globset::GlobSetBuilder::new();
    for p in patterns {
        let glob = globset::GlobBuilder::new(p)
            .literal_separator(true)
            .case_insensitive(true)
            .build()
            .unwrap();
        set.add(glob);
    }
    set.build().unwrap().is_match(path)
}

/// R-CFG-01 for specialists: an owner who empties `guard.protected_paths` still has every specialist's canon and
/// proof and every instrument protected.
#[test]
fn specialist_dir_is_protected() {
    let tmp = tempfile::tempdir().unwrap();
    let p = Project::load(&write_cfg(tmp.path(), TEAM_CFG)).unwrap();
    assert!(p.cfg.guard.protected_paths.is_empty(), "the owner's list is empty");
    let appended = [
        "specialists/*/canon/**",
        "specialists/*/proof/**",
        "specialists/alpha/canon/**",
        "specialists/alpha/proof/**",
        "specialists/head/canon/**",
        "specialists/head/proof/**",
        "bench/judges/**",
        "bench/budgets.toml",
    ];
    let globs = protected_paths(&p.cfg);
    assert_eq!(globs, appended);
    for path in [
        "specialists/alpha/canon/charter.md",
        "specialists/alpha/proof/exam.toml",
        "Specialists/Alpha/Proof/golden/frame.png",
        "specialists/head/canon/standards.md",
        "bench/judges/score.py",
        "bench/budgets.toml",
    ] {
        assert!(protects(&globs, path), "{path} not in {globs:?}");
    }
    for path in [
        "specialists/alpha/playbook/lessons.md",
        "specialists/alpha/research/dossier.md",
        "docs/guide/intro.md",
        "bench/readme.md",
    ] {
        assert!(!protects(&globs, path), "{path} in {globs:?}");
    }

    // The owner's own entries come first, and an appended glob already listed is not repeated.
    let mut c = p.cfg.clone();
    c.guard.protected_paths = vec!["caster.toml".into(), "bench/budgets.toml".into()];
    let mut want = vec!["caster.toml", "bench/budgets.toml"];
    want.extend(appended.iter().filter(|g| **g != "bench/budgets.toml"));
    assert_eq!(protected_paths(&c), want);

    // An ID is matched literally: a glob character in it neither widens nor breaks the pattern. The directory of
    // a specialist no config declares is protected all the same, by the `specialists/*` globs.
    let mut c = valid();
    c.guard.protected_paths = Vec::new();
    c.specialists.insert("a*".into(), SpecialistSection::default());
    let globs = protected_paths(&c);
    let own: Vec<String> = globs
        .iter()
        .filter(|g| !g.starts_with("specialists/*/"))
        .cloned()
        .collect();
    assert!(protects(&own, "specialists/a*/canon/notes.md"), "{own:?}");
    assert!(!protects(&own, "specialists/ab/canon/notes.md"), "{own:?}");
    assert!(protects(&globs, "specialists/ab/canon/notes.md"), "{globs:?}");
    assert!(protects(&globs, "specialists/zzz/proof/exam.toml"), "{globs:?}");

    // An instrument glob is trimmed, so every matcher reads the same one; one that names no path of the
    // repository protects nothing and makes the config invalid.
    c.specialists.clear();
    c.schema = 2;
    c.proof.instrument_paths = vec![" bench/judges/** ".into()];
    assert_eq!(
        protected_paths(&c),
        ["specialists/*/canon/**", "specialists/*/proof/**", "bench/judges/**"]
    );
    assert!(validate(&c).is_empty(), "{:?}", validate(&c));
    for bad in ["/bench/**", "../judges/**", "bench/../../x", "@ops/judges/**"] {
        c.proof.instrument_paths = vec![bad.into()];
        let found = validate(&c);
        assert!(
            found
                .iter()
                .any(|f| f.id == "CFG009" && f.key == "proof.instrument_paths" && f.level == FindingLevel::Error),
            "{bad}: {found:?}"
        );
    }
    c.proof.instrument_paths.clear();

    // With no specialist and no instrument only every specialist's directories are appended, and the built-in
    // defaults cover them and the instruments' usual home.
    assert_eq!(
        protected_paths(&c),
        ["specialists/*/canon/**", "specialists/*/proof/**"]
    );
    let defaults = protected_paths(&valid());
    for path in [
        "specialists/any/canon/charter.md",
        "specialists/any/proof/exam.toml",
        "tools/proof/judge.py",
    ] {
        assert!(protects(&defaults, path), "{path} not in {defaults:?}");
    }
}

#[test]
fn schema_2_file_with_specialists_loads() {
    let tmp = tempfile::tempdir().unwrap();
    let c = Project::load(&write_cfg(tmp.path(), TEAM_CFG)).unwrap().cfg;
    assert_eq!((c.schema, c.schema_needed()), (2, 2));
    let head = &c.specialists["head"];
    assert_eq!(
        (
            head.name.as_str(),
            head.charter.as_str(),
            head.max_parallel,
            head.paused
        ),
        ("Lead", "CORE0", 1, false),
        "the defaults fill what the table leaves out"
    );
    assert!(head.classes.is_empty() && head.models.is_empty() && head.produces.is_empty());
    let alpha = &c.specialists["alpha"];
    assert_eq!(alpha.owns, ["docs/guide/**", "tools/render/**"]);
    assert_eq!((alpha.max_parallel, alpha.paused), (2, true));
    assert_eq!(alpha.models["lane"], "sonnet");
    assert_eq!(
        (alpha.produces[0].path.as_str(), alpha.produces[0].to.as_slice()),
        ("docs/guide/*.toml", ["head".to_string()].as_slice())
    );
    let (voice, render) = (&alpha.classes["voice"], &alpha.classes["render"]);
    assert!(voice.taste);
    assert!(
        (voice.sample - 1.0).abs() < f64::EPSILON,
        "an omitted rate checks every deliverable"
    );
    assert!(!render.taste && (render.sample - 0.2).abs() < f64::EPSILON);
    assert_eq!(render.paths, ["tools/render/**"]);
    let proof = &c.proof;
    assert_eq!(proof.instrument_paths, ["bench/judges/**", "bench/budgets.toml"]);
    assert_eq!(
        (
            proof.night.as_str(),
            proof.evidence_cap_mb,
            proof.evidence_keep_days,
            proof.max_jobs
        ),
        ("01:00-06:00", 32, 30, 2)
    );
    assert_eq!(proof.env, ["MODE=proof"]);
    let o = &c.owner;
    assert_eq!(
        (o.request_grace_s, o.quote_hold_over, o.vocative, o.away_after_days),
        (30, 15, true, 3)
    );
    assert!(validate(&c).is_empty(), "{:?}", validate(&c));
    assert!(
        lint_project(TEAM_CFG, None).is_empty(),
        "{:?}",
        lint_project(TEAM_CFG, None)
    );
}

#[test]
fn schema_1_file_with_specialist_tables_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join(PROJECT_FILE);
    let cases = [
        TEAM_CFG.replacen("schema = 2", "schema = 1", 1),
        format!("{MAIN_CFG}\n[specialists.head]\nslices = [\"H*\"]\ncharter = \"H0\"\n"),
        format!("{MAIN_CFG}\n[proof]\ninstrument_paths = [\"bench/**\"]\n"),
    ];
    for text in &cases {
        write_cfg(tmp.path(), text);
        let e = Project::load(&f).unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigInvalid, "{text}: {}", e.message);
        assert!(
            e.message.contains("CFG003 schema") && e.message.contains("set schema = 2"),
            "{}",
            e.message
        );
        let run = e.remediation.and_then(|r| r.command);
        assert_eq!(run.as_deref(), Some("caster config migrate --plan"));
        let found = ids_of(&lint_project(text, None));
        assert!(found.contains(&("CFG003".into(), "schema".into())), "{found:?}");
        // Saying schema 2 is all it takes.
        write_cfg(tmp.path(), &text.replacen("schema = 1", "schema = 2", 1));
        assert!(Project::load(&f).is_ok(), "{text}");
    }
    // What a schema-1 caster would drop without losing anything loads at schema 1: an empty `[specialists]`,
    // `[proof]` at its defaults, and the new `[owner]` keys.
    let harmless = format!("{MAIN_CFG}\n[owner]\nvocative = true\n\n[specialists]\n\n[proof]\nmax_jobs = 1\n");
    write_cfg(tmp.path(), &harmless);
    let c = Project::load(&f).unwrap().cfg;
    assert_eq!((c.schema, c.schema_needed(), c.owner.vocative), (1, 1, true));
}

#[test]
fn schema_3_is_still_schema_newer() {
    let tmp = tempfile::tempdir().unwrap();
    let f = write_cfg(tmp.path(), &TEAM_CFG.replacen("schema = 2", "schema = 3", 1));
    let e = Project::load(&f).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigSchemaNewer);
    assert!(
        e.message.contains("schema 3 is newer than this caster reads (2)"),
        "{}",
        e.message
    );
    let mut c = valid();
    c.schema = 3;
    assert_eq!(ids_of(&validate(&c)), [("CFG003".to_string(), "schema".to_string())]);
    write_cfg(tmp.path(), &MAIN_CFG.replacen("schema = 1", "schema = 0", 1));
    let e = Project::load(&f).unwrap_err();
    assert!(e.message.contains("schema must be 1 or 2"), "{}", e.message);
    // The user config keeps schema 1: its schema 2 is newer.
    let user = tmp.path().join("config.toml");
    fs::write(&user, "schema = 2\n").unwrap();
    assert_eq!(load_user(Some(&user)).unwrap_err().code, ErrorCode::ConfigSchemaNewer);
    assert_eq!(
        ids_of(&lint_user("schema = 2\n")),
        [("CFG003".to_string(), "schema".to_string())]
    );
}

#[test]
fn specialist_keys_are_known_to_the_key_table() {
    let raw: toml::Table = TEAM_CFG.parse().unwrap();
    let found = unknown_keys(&raw, ConfigFile::Project);
    assert!(found.is_empty(), "{found:?}");
    let typos: toml::Table = "[owner]\nvocativ = true\n[proof]\nnigth = \"\"\n[specialists.alpha]\nonws = []\n\
                              models = { lane = \"opus\", janitor = \"opus\" }\n\
                              [specialists.alpha.classes.look]\ntaste = true\nsampel = 0.5\n\
                              [[specialists.alpha.produces]]\npath = \"x\"\ntoo = []\n"
        .parse()
        .unwrap();
    assert_eq!(
        sorted_keys(unknown_keys(&typos, ConfigFile::Project)),
        [
            "owner.vocativ",
            "proof.nigth",
            "specialists.alpha.classes.look.sampel",
            "specialists.alpha.models.janitor",
            "specialists.alpha.onws",
            "specialists.alpha.produces[0].too",
        ]
    );
    for (key, default) in [
        ("specialists.alpha.max_parallel", json!(1)),
        ("specialists.alpha.paused", json!(false)),
        ("specialists.alpha.owns", json!([])),
        ("specialists.alpha.classes.look.sample", json!(1.0)),
        ("specialists.alpha.classes.look.taste", json!(false)),
        ("specialists.alpha.produces[0].to", json!([])),
        ("specialists.alpha.models.lane", json!("opus")),
        ("specialists.alpha.models.reviewer", json!("sonnet")),
        ("proof.instrument_paths", json!([])),
        ("proof.night", json!("")),
        ("proof.evidence_cap_mb", json!(64)),
        ("proof.evidence_keep_days", json!(90)),
        ("proof.max_jobs", json!(1)),
        ("owner.request_grace_s", json!(60)),
        ("owner.quote_hold_over", json!(15)),
        ("owner.vocative", json!(false)),
        ("owner.away_after_days", json!(3)),
    ] {
        let d = explain(key).unwrap_or_else(|| panic!("{key} does not explain"));
        assert_eq!((d.file, d.default), (ConfigFile::Project, default), "{key}");
    }
    assert!(
        explain("specialists.alpha.models.janitor").is_none(),
        "not an engine role"
    );
    // Both tables are caster.toml's: in the user config they are scope errors.
    let user: toml::Table = "[specialists.alpha]\nname = \"x\"\n[proof]\nmax_jobs = 1\n"
        .parse()
        .unwrap();
    assert_eq!(
        sorted_keys(scope_check(&toml::Table::new(), &user)),
        ["proof", "specialists"]
    );
}

// ---------------------------------------------------------------------------------------------------------------
// CFG030-CFG035 (docs/design/specialists.md §9.1).

fn team() -> ProjectConfig {
    toml::from_str(TEAM_CFG).unwrap()
}

/// The findings of one code, as (key, message).
fn of_code(c: &ProjectConfig, code: &str) -> Vec<(String, String)> {
    validate(c)
        .into_iter()
        .filter(|f| f.id == code)
        .map(|f| (f.key, f.message))
        .collect()
}

fn spec<'a>(c: &'a mut ProjectConfig, id: &str) -> &'a mut SpecialistSection {
    c.specialists.get_mut(id).unwrap()
}

#[test]
fn valid_specialist_config_has_no_findings() {
    assert!(validate(&team()).is_empty(), "{:?}", validate(&team()));
    // A larger layout in the shape of the design's example: tracks by prefix, brace and wildcard globs, a class
    // for every kind of path, a produced path in one's own tree, a name that is not an act, owns beside owns.
    let big: ProjectConfig = toml::from_str(
        r#"schema = 2
[project]
id = "demo"
[gate]
verify = "echo main"

[specialists.head]
name = "Lead"
slices = ["F*", "CORE*", "H*"]
charter = "HQ0"
owns = ["src/Core/Stats/**", "src/Core/Sim/**", "tools/dev/**", "schemas/**"]
lenses = ["architecture", "tests"]

[specialists.look]
name = "Ana"
slices = ["GFX*"]
charter = "GFX0"
owns = ["game/shaders/**", "game/look/**", "game/{vfx,data/effects}/**", "tools/blender/"]
models = { lane = "sonnet", reviewer = "opus" }
produces = [{ path = "game/look/*.tres", to = ["head", "sound"] }]

[specialists.look.classes]
look = { taste = true, paths = ["game/look/**"] }
vfx = { sample = 0.33, paths = ["game/vfx/**", "game/data/effects/*.tres"] }
shader = { sample = 0.2, paths = ["game/shaders/*.gdshader"] }
pipeline = { sample = 0.05, paths = ["tools/blender/**/*.py"] }

[specialists.sound]
name = "Bruno"
slices = ["SND*", "MUS*"]
charter = "SND0"
owns = ["game/audio/**", "game/src/Core/Audio*/**", "src/Core/Audio/**"]
paused = true

[specialists.sound.classes]
mix = { sample = 1.0, paths = ["game/audio/**/*.ogg"] }
"#,
    )
    .unwrap();
    assert!(validate(&big).is_empty(), "{:?}", validate(&big));
    // One specialist alone, and one with no owns (review-only), are fine too.
    let mut solo = team();
    solo.specialists.remove("alpha");
    assert!(validate(&solo).is_empty(), "{:?}", validate(&solo));
    spec(&mut solo, "head").owns.clear();
    assert!(validate(&solo).is_empty(), "{:?}", validate(&solo));
    // No specialists at all: nothing to check.
    assert!(validate(&valid()).is_empty());
}

#[test]
fn cfg030_overlapping_owns_between_specialists() {
    // Owns: a tree inside another's tree, the same tree, a file under a tree, a brace that hides the overlap.
    for (mine, theirs) in [
        ("src/core/sub/**", "src/core/**"),
        ("docs/guide/**", "docs/guide/**"),
        ("docs/guide/a.md", "docs/guide/**"),
        ("docs/guide/*.md", "docs/**/*.md"),
        ("docs/{guide,ref}/**", "docs/ref/**"),
        ("src/core/", "src/core/x/y.rs"),
        ("**/*.png", "docs/guide/*.png"),
        // Case: one directory on Windows and on a case-insensitive macOS volume (SEC.a).
        ("Src/**", "src/**"),
        ("docs/Guide/*.MD", "docs/guide/*.md"),
    ] {
        let mut c = team();
        spec(&mut c, "alpha").owns = vec![mine.into()];
        spec(&mut c, "alpha").classes.clear();
        spec(&mut c, "alpha").produces.clear();
        spec(&mut c, "head").owns = vec![theirs.into()];
        let found = of_code(&c, "CFG030");
        assert_eq!(found.len(), 1, "{mine} against {theirs}: {:?}", validate(&c));
        assert_eq!(found[0].0, "specialists.alpha.owns");
        assert!(found[0].1.contains(mine) && found[0].1.contains("head"), "{found:?}");
    }
    // Class paths count: a class path of one specialist against the owns of another.
    let mut c = team();
    spec(&mut c, "alpha").classes.get_mut("render").unwrap().paths = vec!["src/core/gen/**".into()];
    let found = of_code(&c, "CFG030");
    assert_eq!(found.len(), 1, "{found:?}");
    // Slices: a glob inside another's, and the same glob.
    for (mine, theirs) in [
        ("CORE1*", "CORE*"),
        ("CORE*", "CORE*"),
        ("C*", "CORE*"),
        ("{DOC,CORE}*", "CORE*"),
    ] {
        let mut c = team();
        spec(&mut c, "alpha").slices = vec![mine.into()];
        spec(&mut c, "alpha").charter = "DOC0".into();
        spec(&mut c, "head").slices = vec![theirs.into()];
        let found = of_code(&c, "CFG030");
        assert_eq!(found.len(), 1, "{mine} against {theirs}: {found:?}");
        assert_eq!(found[0].0, "specialists.alpha.slices");
    }
    // What does not overlap: other trees, other file kinds in one tree, other prefixes, a tree and its sibling.
    for (mine, theirs) in [
        ("src/core/**", "src/core2/**"),
        ("src/core/*.rs", "src/core/*.md"),
        ("docs/guide/**", "docs/guide.md"),
        ("docs/guide", "docs/guide/**"),
        ("a/*/x", "a/**/y"),
        ("src/a?/**", "src/b?/**"),
        ("src/[ab]/**", "src/[cd]/**"),
        ("src/{a,b}/**", "src/{c,d}/**"),
    ] {
        let mut c = team();
        spec(&mut c, "alpha").owns = vec![mine.into()];
        spec(&mut c, "alpha").classes.clear();
        spec(&mut c, "alpha").produces.clear();
        spec(&mut c, "head").owns = vec![theirs.into()];
        assert!(of_code(&c, "CFG030").is_empty(), "{mine} against {theirs}");
    }
    for (mine, theirs) in [
        ("CORE1", "COREX"),
        ("DOC*", "CORE*"),
        ("A1-*", "A2-*"),
        ("{A,B}1", "{C,D}1"),
    ] {
        let mut c = team();
        spec(&mut c, "alpha").slices = vec![mine.into()];
        spec(&mut c, "head").slices = vec![theirs.into()];
        assert!(of_code(&c, "CFG030").is_empty(), "{mine} against {theirs}");
    }
    // A glob that does not compile is CFG009 and stays out of the comparison.
    let mut c = team();
    spec(&mut c, "alpha").owns = vec!["src/core/[".into()];
    spec(&mut c, "alpha").classes.clear();
    assert!(of_code(&c, "CFG030").is_empty());
    assert!(of_code(&c, "CFG009").iter().any(|f| f.0 == "specialists.alpha.owns"));
    // Findings are errors: the config is refused.
    let mut c = team();
    spec(&mut c, "alpha").owns = vec!["src/core/**".into()];
    assert!(
        validate(&c)
            .iter()
            .any(|f| f.id == "CFG030" && f.level == FindingLevel::Error)
    );
}

#[test]
fn cfg031_charter_not_track_zero_or_head_missing() {
    // No Head once any specialist exists.
    let mut c = team();
    c.specialists.remove("head");
    assert_eq!(
        of_code(&c, "CFG031").iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
        ["specialists"]
    );
    let mut c = team();
    c.specialists.clear();
    assert!(of_code(&c, "CFG031").is_empty(), "no specialist, no Head required");
    // A charter that is not a track, does not end in the milestone 0, or is empty.
    for bad in ["", "doc0", "DOC", "DOC1", "DOC10", "0", "DOC0-S1", "DOC 0"] {
        let mut c = team();
        spec(&mut c, "alpha").charter = bad.into();
        let found = of_code(&c, "CFG031");
        assert_eq!(found.len(), 1, "{bad:?}: {found:?}");
        assert_eq!(found[0].0, "specialists.alpha.charter");
    }
    // A charter that is a track but not covered by the specialist's own slices, even when another's cover it.
    let mut c = team();
    spec(&mut c, "alpha").charter = "CORE0".into();
    let found = of_code(&c, "CFG031");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("not covered"), "{found:?}");
    // Covered by any one of several globs.
    let mut c = team();
    spec(&mut c, "alpha").slices = vec!["X*".into(), "D?C*".into()];
    assert!(of_code(&c, "CFG031").is_empty());
    // The shape follows [ids]: a project whose tracks are its own pattern.
    let mut c = team();
    c.ids.track = "[A-Z]{2,4}[0-9]".into();
    spec(&mut c, "alpha").charter = "DOC0".into();
    assert!(of_code(&c, "CFG031").is_empty(), "{:?}", validate(&c));
    spec(&mut c, "alpha").charter = "D0".into();
    assert_eq!(
        of_code(&c, "CFG031").len(),
        1,
        "not a track of [ids] (and so not reported as uncovered)"
    );
}

#[test]
fn cfg032_bad_specialist_id_and_unknown_models_role() {
    for ok in ["a", "head", "a1", "my-front", "a-1-b", &"x".repeat(32)] {
        let mut c = team();
        let s = c.specialists.remove("alpha").unwrap();
        c.specialists.insert(ok.into(), s);
        assert!(of_code(&c, "CFG032").is_empty(), "{ok}");
    }
    for bad in ["1a", "-a", "A", "Alpha", "a_b", "a.b", "a b", "é", &"x".repeat(33)] {
        let mut c = team();
        let s = c.specialists.remove("alpha").unwrap();
        c.specialists.insert(bad.into(), s);
        let found = of_code(&c, "CFG032");
        assert_eq!(found.len(), 1, "{bad:?}: {found:?}");
        assert_eq!(found[0].0, format!("specialists.{bad}"));
    }
    // models keys: every engine role passes, no other name does.
    let engine = [
        "orchestrator",
        "lane",
        "reviewer",
        "fixer",
        "brief_writer",
        "merger",
        "scribe",
        "digest",
        "planner",
        "decider",
    ];
    let mut c = team();
    for r in engine {
        spec(&mut c, "alpha").models.insert(r.into(), "sonnet".into());
    }
    assert!(of_code(&c, "CFG032").is_empty(), "{:?}", of_code(&c, "CFG032"));
    for bad in ["owner", "subagent", "interactive", "janitor", "Lane", ""] {
        let mut c = team();
        spec(&mut c, "alpha").models.insert(bad.into(), "sonnet".into());
        let found = of_code(&c, "CFG032");
        assert_eq!(found.len(), 1, "{bad:?}: {found:?}");
        assert_eq!(found[0].0, format!("specialists.alpha.models.{bad}"));
    }
}

#[test]
fn engine_roles_are_the_roles_with_a_roles_entry() {
    let table = serde_json::to_value(RolesSection::default()).unwrap();
    for r in caster_contracts::ledger::Role::ALL {
        assert_eq!(
            specialists::is_engine_role(*r),
            table.get(r.as_str()).is_some(),
            "{}",
            r.as_str()
        );
    }
}

#[test]
fn cfg033_class_paths_outside_owns_and_sample_range() {
    // Outside: another tree, wider than owns, a tree with no owns at all.
    for bad in ["tools/**", "docs/**", "**", "docs/other/x.md", "src/**/*.rs"] {
        let mut c = team();
        spec(&mut c, "alpha").classes.get_mut("voice").unwrap().paths = vec![bad.into()];
        let found = of_code(&c, "CFG033");
        assert_eq!(found.len(), 1, "{bad}: {:?}", validate(&c));
        assert_eq!(found[0].0, "specialists.alpha.classes.voice.paths");
    }
    let mut c = team();
    spec(&mut c, "alpha").owns.clear();
    assert_eq!(
        of_code(&c, "CFG033").len(),
        2,
        "class paths of a specialist that owns nothing"
    );
    // Inside: the same glob, a subtree, a file, a narrower wildcard, a brace of owned trees.
    for ok in [
        "docs/guide/**",
        "docs/guide/sub/**",
        "docs/guide/a.md",
        "docs/guide/*.md",
        "docs/guide/**/*.md",
        "docs/guide/",
        "tools/render/{a,b}/**",
        "{docs/guide,tools/render}/**",
        "./docs/guide/x",
    ] {
        let mut c = team();
        spec(&mut c, "alpha").classes.get_mut("voice").unwrap().paths = vec![ok.into()];
        assert!(of_code(&c, "CFG033").is_empty(), "{ok}");
    }
    // Owned by a wildcard owns glob.
    let mut c = team();
    spec(&mut c, "alpha").owns = vec!["docs/*/gen/**".into(), "x/p*".into()];
    spec(&mut c, "alpha").classes.get_mut("voice").unwrap().paths = vec!["docs/a/gen/z/**".into(), "x/pq*".into()];
    spec(&mut c, "alpha").classes.remove("render");
    spec(&mut c, "alpha").produces.clear();
    assert!(of_code(&c, "CFG033").is_empty(), "{:?}", validate(&c));
    // sample: from 0.05 to 1.
    for (s, ok) in [
        (0.05, true),
        (0.5, true),
        (1.0, true),
        (0.049, false),
        (0.0, false),
        (1.01, false),
        (-1.0, false),
        (f64::NAN, false),
    ] {
        let mut c = team();
        spec(&mut c, "alpha").classes.get_mut("render").unwrap().sample = s;
        let found = of_code(&c, "CFG033");
        assert_eq!(found.is_empty(), ok, "{s}: {found:?}");
        if !ok {
            assert_eq!(found[0].0, "specialists.alpha.classes.render.sample");
        }
    }
}

#[test]
fn cfg034_display_name_collisions_act_words_and_id_shapes() {
    // Duplicates compare without case and spacing; an unnamed specialist collides with nobody.
    let mut c = team();
    spec(&mut c, "alpha").name = " lead ".into();
    let found = of_code(&c, "CFG034");
    assert_eq!(found.len(), 1, "{found:?}");
    // ... and without accents, as the engine replaces names in its prompts: one word never names two specialists,
    // nor a display name another's ID.
    let mut c = team();
    spec(&mut c, "alpha").name = "LÉAD".into();
    let found = of_code(&c, "CFG034");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("also the name of"), "{found:?}");
    let mut c = team();
    spec(&mut c, "alpha").name = "Héad".into();
    let found = of_code(&c, "CFG034");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("ID of another specialist (head)"), "{found:?}");
    let mut c = team();
    spec(&mut c, "head").name = "Álpha".into();
    assert!(
        of_code(&c, "CFG034")
            .iter()
            .any(|f| f.1.contains("ID of another specialist (alpha)")),
        "{:?}",
        of_code(&c, "CFG034")
    );
    let mut c = team();
    spec(&mut c, "alpha").name = String::new();
    spec(&mut c, "head").name = String::new();
    assert!(of_code(&c, "CFG034").is_empty());
    // Act words: the go, hold, sign-off, cancel, team and machine words of every locale, the design's fixed words, the
    // project's own.
    let mut c = team();
    c.owner.go_words = vec!["Vai".into()];
    c.owner.hold_words = vec!["espera!".into()];
    for word in [
        "go",
        "GO",
        "hold",
        "pause",
        "Sign-off",
        "signoff",
        "sign off",
        "continua",
        "segue",
        "pode seguir",
        "pausa",
        "para",
        "aprovo",
        "cancela",
        "ensina",
        "aceito",
        "escapou",
        "efetivar",
        "allow",
        "accept",
        "certify",
        "teach",
        "cancel",
        "Equipe",
        "pessoal",
        "Team",
        "vai",
        "Espera",
        "Go.",
        "Machine",
        "Libera a Máquina",
    ] {
        spec(&mut c, "alpha").name = word.into();
        let found = of_code(&c, "CFG034");
        assert_eq!(found.len(), 1, "{word}: {found:?}");
        assert!(found[0].1.contains("act word"), "{found:?}");
    }
    // Not equal to an act word: it merely contains one.
    for ok in ["Gordon", "Holden", "Goal", "Allowance", "Ana", "Sign", "Pausanias"] {
        spec(&mut c, "alpha").name = ok.into();
        assert!(of_code(&c, "CFG034").is_empty(), "{ok}");
    }
    // Shapes: a question ID, a slice ID of the project's grammar.
    for bad in ["Q1", "q12", "Q007", "DOC1", "G12-S3", "DOC0", "A1-B2", "R12"] {
        spec(&mut c, "alpha").name = bad.into();
        let found = of_code(&c, "CFG034");
        assert_eq!(found.len(), 1, "{bad}: {found:?}");
    }
    for ok in ["Q", "Quinn", "Q1x", "Doc", "Ana2", "Rex", "Ana-1"] {
        spec(&mut c, "alpha").name = ok.into();
        assert!(of_code(&c, "CFG034").is_empty(), "{ok}: {:?}", of_code(&c, "CFG034"));
    }
}

/// The open ends SP1.b left to the requests (specialists §5.1): `caster request` reads a name as an ID first and
/// `caster cancel` takes `R<n>`, so a display name may be neither another specialist's ID nor a request ID.
#[test]
fn cfg034_refuses_request_id_shapes_and_other_specialists_ids() {
    let mut c = team();
    for bad in ["R12", "r7", "R0", "R0012"] {
        spec(&mut c, "alpha").name = bad.into();
        let found = of_code(&c, "CFG034");
        assert_eq!(found.len(), 1, "{bad}: {found:?}");
        assert!(found[0].1.contains("request ID (R<n>)"), "{bad}: {found:?}");
    }
    // Another specialist's ID, in any case; the Head's ID even for a project that would not declare it.
    for (bad, other) in [("head", "head"), ("HEAD", "head"), (" Alpha ", "alpha")] {
        let who = if other == "alpha" { "head" } else { "alpha" };
        let mut c = team();
        spec(&mut c, who).name = bad.into();
        let found = of_code(&c, "CFG034");
        assert_eq!(found.len(), 1, "{bad}: {found:?}");
        assert!(
            found[0].1.contains(&format!("the ID of another specialist ({other})")),
            "{found:?}"
        );
        assert_eq!(found[0].0, format!("specialists.{who}.name"));
    }
    // Its own ID is its own name; a name that only starts like an ID or a request ID is fine.
    for ok in ["alpha", "Alpha", "R2D2", "Rex", "R", "alphas", "headline"] {
        let mut c = team();
        spec(&mut c, "alpha").name = ok.into();
        assert!(of_code(&c, "CFG034").is_empty(), "{ok}: {:?}", of_code(&c, "CFG034"));
    }
    // The Head may go by `Head`: in a prompt `Head,` is the Head's whatever its name (SP7.b).
    let mut c = team();
    spec(&mut c, "head").name = "Head".into();
    assert!(of_code(&c, "CFG034").is_empty(), "{:?}", of_code(&c, "CFG034"));
}

#[test]
fn cfg035_produces_inside_foreign_owns_or_unknown_specialist() {
    // An unknown target, among a known one.
    let mut c = team();
    spec(&mut c, "alpha").produces[0].to = vec!["head".into(), "ghost".into()];
    let found = of_code(&c, "CFG035");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "specialists.alpha.produces[0].to");
    // A path inside another specialist's owns, however narrow, and one that is wider is not inside.
    for (path, inside) in [
        ("src/core/x.rs", true),
        ("src/core/**", true),
        ("src/core/a/*.toml", true),
        ("src/{core,other}/x", false),
        ("src/**", false),
        ("src/*", false),
        ("docs/guide/*.toml", false),
        ("build/out/**", false),
    ] {
        let mut c = team();
        spec(&mut c, "alpha").produces[0].path = path.into();
        let found = of_code(&c, "CFG035");
        assert_eq!(!found.is_empty(), inside, "{path}: {found:?}");
        if inside {
            assert_eq!(found[0].0, "specialists.alpha.produces[0].path");
        }
    }
    // A specialist may produce into its own tree, and to itself or to nobody.
    let mut c = team();
    spec(&mut c, "alpha").produces[0].to = vec!["alpha".into()];
    assert!(of_code(&c, "CFG035").is_empty());
    spec(&mut c, "alpha").produces[0].to = Vec::new();
    assert!(of_code(&c, "CFG035").is_empty());
}

#[test]
fn a_config_with_a_specialist_error_is_refused_on_load() {
    let tmp = tempfile::tempdir().unwrap();
    let bad = TEAM_CFG.replace("owns = [\"src/core/**\"]", "owns = [\"docs/**\"]");
    let e = Project::load(&write_cfg(tmp.path(), &bad)).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid, "{}", e.message);
    assert!(e.message.contains("CFG030"), "{}", e.message);
    let found = ids_of(&lint_project(&bad, None));
    assert!(
        found.contains(&("CFG030".into(), "specialists.alpha.owns".into())),
        "{found:?}"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The specialist of a slice (docs/design/specialists.md §3.5, §9.2).

#[test]
fn specialist_of_a_slice_is_its_charters_or_its_slices_globs() {
    let c = team();
    for (slice, want) in [
        ("DOC1-S2", Some("alpha")),
        ("DOC0", Some("alpha")),
        ("DOC0-S1", Some("alpha")),
        ("CORE3-A1", Some("head")),
        ("CORE0-S4", Some("head")),
        // No specialist's slices, and not an ID of the grammar.
        ("G1-S1", None),
        ("doc1-s2", None),
        ("DOC1-S2 ", None),
        ("", None),
    ] {
        assert_eq!(specialist_of(&c, slice), want, "{slice:?}");
    }
    // A project with no specialist: none, whatever the slice.
    assert_eq!(specialist_of(&valid(), "DOC1-S2"), None);

    // The globs match the whole ID, not its track alone.
    let mut by_step = team();
    spec(&mut by_step, "alpha").slices = vec!["DOC1-*".into()];
    assert_eq!(specialist_of(&by_step, "DOC1-S2"), Some("alpha"));
    assert_eq!(specialist_of(&by_step, "DOC2-S1"), None);

    // A charter ID is its charter's specialist's, whatever glob of another also matches it.
    let mut claimed = team();
    spec(&mut claimed, "head").slices.push("DOC0-*".into());
    assert_eq!(specialist_of(&claimed, "DOC0-S1"), Some("alpha"));
    // A slice two specialists claim is nobody's, and so is a charter two specialists name.
    let mut both = team();
    spec(&mut both, "head").slices.push("DOC1-*".into());
    assert_eq!(specialist_of(&both, "DOC1-S2"), None);
    assert_eq!(specialist_of(&both, "DOC2-S2"), Some("alpha"));
    spec(&mut both, "head").charter = "DOC0".into();
    assert_eq!(specialist_of(&both, "DOC0-S1"), None);
    // A paused specialist still owns its slices: pausing is the scheduler's, not the mapping's.
    assert!(team().specialists["alpha"].paused);
}

/// FOREIGN_HANDOFF (docs/design/specialists.md §5.2, §7.5): a file another specialist's `produces` lists, changed
/// from a slice off its tracks, read in every spelling the charter scope reads.
#[test]
fn foreign_handoffs_read_paths_as_the_charter_scope() {
    let c = team();
    let paths = |ps: &[&str]| ps.iter().map(|p| (*p).to_string()).collect::<Vec<String>>();
    let file = "docs/guide/spec.toml";
    // The producer's own tracks, its charter slice included, change its hand-off.
    for slice in ["DOC1-S2", "DOC0-S1"] {
        assert_eq!(foreign_handoffs(&c, slice, &paths(&[file])).unwrap(), vec![], "{slice}");
    }
    // Every other slice: the consumer's (the Head here), one of no specialist, one outside the grammar.
    for slice in ["CORE1-S1", "G1-S1", "doc1-s2"] {
        assert_eq!(
            foreign_handoffs(&c, slice, &paths(&[file])).unwrap(),
            vec![(file.to_string(), "alpha".to_string())],
            "{slice}"
        );
    }
    // Each spelling Windows or a case-insensitive file system reads as the hand-off, once, `/`-separated; files
    // beside it or below it are not it.
    for p in [
        "DOCS/Guide/SPEC.TOML",
        "docs\\guide\\spec.toml",
        "docs/guide/spec.toml.",
        "docs/guide/spec.toml ",
        "docs/guide/spec.toml::$DATA",
        "docs/guide./spec.toml",
    ] {
        let found = foreign_handoffs(&c, "CORE1-S1", &paths(&[p, p])).unwrap();
        assert_eq!(found.len(), 1, "{p:?}: {found:?}");
        assert_eq!(found[0].1, "alpha");
    }
    let beside = paths(&["docs/guide/spec.md", "docs/guide/sub/spec.toml", "docs/spec.toml"]);
    assert_eq!(foreign_handoffs(&c, "CORE1-S1", &beside).unwrap(), vec![]);
    // A component that may be an 8.3 short name stands for any name in its directory: refused wherever the path
    // could then name a hand-off file, and only there; the producer's own slice still changes it.
    for p in [
        "DOCS~1/GUIDE~1/SPEC~1.TOM",
        "docs/GUIDE~1/spec.toml",
        "docs/guide/SPEC~12.TOM",
    ] {
        let found = foreign_handoffs(&c, "CORE1-S1", &paths(&[p])).unwrap();
        assert_eq!(found, vec![(p.to_string(), "alpha".to_string())], "{p:?}");
        assert_eq!(foreign_handoffs(&c, "DOC1-S2", &paths(&[p])).unwrap(), vec![], "{p:?}");
    }
    let short_beside = paths(&["docs/guide/sub/SPEC~1.TOM", "assets/IMG~1.PNG", "DOCS~1/x.toml"]);
    assert_eq!(foreign_handoffs(&c, "CORE1-S1", &short_beside).unwrap(), vec![]);
    // A slice two specialists claim is nobody's, so it is off the producer's tracks.
    let mut claimed = team();
    spec(&mut claimed, "head").slices.push("DOC1-*".into());
    assert_eq!(
        foreign_handoffs(&claimed, "DOC1-S2", &paths(&[file])).unwrap(),
        vec![(file.to_string(), "alpha".to_string())]
    );
    // A `\` in a `produces` glob is a separator, as CFG035 reads it.
    let mut slashed = team();
    spec(&mut slashed, "alpha").produces[0].path = "docs\\guide\\*.toml".into();
    assert_eq!(
        foreign_handoffs(&slashed, "CORE1-S1", &paths(&[file])).unwrap(),
        vec![(file.to_string(), "alpha".to_string())]
    );
    // A file two specialists produce: a slice of either changes it, any other slice does not.
    let mut both = team();
    spec(&mut both, "head").produces = both.specialists["alpha"].produces.clone();
    assert_eq!(foreign_handoffs(&both, "CORE1-S1", &paths(&[file])).unwrap(), vec![]);
    assert_eq!(foreign_handoffs(&both, "DOC1-S1", &paths(&[file])).unwrap(), vec![]);
    assert_eq!(
        foreign_handoffs(&both, "G1-S1", &paths(&[file])).unwrap(),
        vec![(file.to_string(), "alpha".to_string())]
    );
    // No hand-off files: nothing to refuse; a glob that does not compile fails closed.
    assert_eq!(foreign_handoffs(&valid(), "G1-S1", &paths(&[file])).unwrap(), vec![]);
    let mut broken = team();
    spec(&mut broken, "alpha").produces[0].path = "docs/[guide".into();
    let e = foreign_handoffs(&broken, "DOC1-S1", &paths(&["src/x.rs"])).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid, "{}", e.message);
}

#[test]
fn control_slice_is_a_charter_track_c_step_of_the_grammar() {
    let c = team();
    // A control may still be a specialist's slice by a glob: its contract only drops the block.
    assert!(is_control_slice(&c, "DOC0-C2"));
    assert_eq!(specialist_of(&c, "DOC0-C2"), Some("alpha"));
    for slice in ["DOC0-S1", "DOC1-C2", "doc0-c2", ""] {
        assert!(!is_control_slice(&c, slice), "{slice:?}");
    }
}

#[test]
fn charter_slice_is_a_charter_track_or_its_s_step_by_shape() {
    let c = team();
    // By shape: a track no specialist charters counts too, so no such slice predates its specialist.
    for slice in ["DOC0", "DOC0-S1", "DOC0-S01", "CORE0-S12", "ZED0-S3"] {
        assert!(is_charter_slice(&c, slice), "{slice:?}");
    }
    for slice in [
        "DOC0-C2", "DOC0-T1", "DOC0-W1", "DOC1-S1", "DOC10-S1", "DOC00-S1", "doc0-s1", "DOC0-S", "",
    ] {
        assert!(!is_charter_slice(&c, slice), "{slice:?}");
    }
    let mut bad = c.clone();
    bad.ids.track = "(".into();
    assert!(!is_charter_slice(&bad, "DOC0-S1"), "a grammar that does not compile");
}

/// Specialists §9.3: a charter `S` step of a specialist may change its canon but `notes.md`, and its proof; the
/// Head's also the instrument globs that cannot reach a specialist's directory. Nothing else gets an exemption.
#[test]
fn charter_exempt_globs_exclude_notes_md() {
    let c = team();
    let (id, globs) = charter_exempt(&c, "DOC0-S3").expect("alpha's charter step");
    assert_eq!(id, "alpha");
    let notes = "!specialists/alpha/canon/[nN][oO][tT][eE][sS].[mM][dD]*";
    assert_eq!(
        globs,
        ["specialists/alpha/canon/**", notes, "specialists/alpha/proof/**"]
    );
    // The same globs the protected paths hold, so the exemption names exactly what they protect.
    let protected = protected_paths(&c);
    for g in globs.iter().map(|g| g.trim_start_matches('!')) {
        assert!(
            protected.iter().any(|p| g.starts_with(p.trim_end_matches("/**"))),
            "{g}: {protected:?}"
        );
    }
    // The notes glob takes every name a file system may read as `notes.md`, and no other file of the canon.
    let m = globset::Glob::new(&notes[1..]).unwrap().compile_matcher();
    for name in [
        "notes.md",
        "NOTES.MD",
        "Notes.md",
        "notes.md.",
        "notes.md ",
        "notes.md::$DATA",
        "notes.md.bak",
    ] {
        assert!(m.is_match(format!("specialists/alpha/canon/{name}")), "{name:?}");
    }
    for name in ["charter.md", "standards/notes.md", "my-notes.md", "notes.txt"] {
        assert!(!m.is_match(format!("specialists/alpha/canon/{name}")), "{name:?}");
    }
    // The Head's charter step: its own directory, the instrument globs, and caster's process paths taken back out.
    let (id, head) = charter_exempt(&c, "CORE0-S1").expect("the Head's charter step");
    assert_eq!(id, "head");
    assert_eq!(
        &head[..5],
        [
            "specialists/head/canon/**",
            "!specialists/head/canon/[nN][oO][tT][eE][sS].[mM][dD]*",
            "specialists/head/proof/**",
            "bench/judges/**",
            "bench/budgets.toml",
        ]
    );
    for p in [
        "!caster.toml",
        "!.caster/**",
        "!.caster/hooks/**",
        "!.claude/settings*.json",
        "!.github/workflows/**",
        "!AGENTS.md",
        "!CLAUDE.md",
        "!docs/process/plan.toml",
        "!docs/process/briefs/**",
    ] {
        assert!(head.iter().any(|g| g == p), "{p}: {head:?}");
    }
    assert!(
        !head
            .iter()
            .any(|g| g.starts_with("!tools/proof") || g.starts_with("!specialists/*")),
        "the instruments' home and the specialists' own globs are not taken out: {head:?}"
    );
    // A Head with no usable instrument glob gets its directory alone.
    let mut bare = team();
    bare.proof.instrument_paths = vec!["**".into()];
    assert_eq!(charter_exempt(&bare, "CORE0-S1").unwrap().1.len(), 3);
    // Trials, controls, the bare track, another step of the track, other tracks, a charter track no specialist
    // charters, IDs outside the grammar: none.
    for slice in [
        "DOC0-T1", "DOC0-C2", "DOC0", "DOC0-W1", "DOC1-S1", "DOC10-S1", "ZED0-S1", "G1-S1", "doc0-s1", "DOC0-S1 ", "",
    ] {
        assert_eq!(charter_exempt(&c, slice), None, "{slice:?}");
    }
    // A charter track two specialists name is nobody's.
    let mut both = team();
    spec(&mut both, "head").charter = "DOC0".into();
    assert_eq!(charter_exempt(&both, "DOC0-S1"), None);
    // A charter ID a specialist claims by its slices globs only, not by its charter: none.
    let mut by_glob = team();
    spec(&mut by_glob, "alpha").charter = "DOC9".into();
    assert_eq!(specialist_of(&by_glob, "DOC0-S1"), Some("alpha"));
    assert_eq!(charter_exempt(&by_glob, "DOC0-S1"), None);
    // A grammar that does not compile, and a project with no specialist.
    let mut bad = team();
    bad.ids.track = "(".into();
    assert_eq!(charter_exempt(&bad, "DOC0-S1"), None);
    assert_eq!(charter_exempt(&valid(), "DOC0-S1"), None);

    // An instrument glob that may name a path under `specialists/` never joins the Head's exemption.
    let mut broad = team();
    broad.proof.instrument_paths = [
        "**",
        "**/*.py",
        "*/judge.py",
        "specialists/**",
        "Specialists/alpha/proof/**",
        "./specialists/alpha/canon/x.md",
        "{bench,specialists}/**",
        "[s]pecialists/**",
        "?pecialists/**",
        "bench/../specialists/alpha/proof/**",
        "\u{17f}pecialists/**",
        "specialists./alpha/proof/**",
        "specialists /alpha/proof/**",
        "SPECIA~1/alpha/proof/**",
        "!bench/x",
        "@ops/x",
        "/abs/x",
        "C:/abs/x",
        " ",
        "tools/proof/**",
        "./tools\\judges/*.py",
        "bench.toml",
    ]
    .map(str::to_string)
    .to_vec();
    let (_, head) = charter_exempt(&broad, "CORE0-S2").unwrap();
    let instruments: Vec<&String> = head[3..].iter().filter(|g| !g.starts_with('!')).collect();
    assert_eq!(
        instruments,
        ["tools/proof/**", "./tools\\judges/*.py", "bench.toml"],
        "only instruments that provably stay outside specialists/"
    );
    // A specialist other than the Head never gets the instruments.
    let (_, alpha) = charter_exempt(&broad, "DOC0-S1").unwrap();
    assert_eq!(alpha.len(), 3, "{alpha:?}");
}

/// Specialists §7.5 `CHARTER_SCOPE`: every directory's canon and proof under `specialists/`, configured or not, and
/// every instrument glob, whatever the owner's guard list says; and every glob the charter exemption grants lies
/// inside that scope.
#[test]
fn charter_scope_covers_every_specialist_dir_and_the_instruments() {
    let c = team();
    assert!(c.guard.protected_paths.is_empty());
    let scope = charter_scoped(&c);
    for g in [
        "specialists",
        "specialists/*",
        "specialists/*/canon/**",
        "specialists/*/canon",
        "specialists/*/proof/**",
        "specialists/*/proof",
        "specialists/alpha/canon/**",
        "specialists/head/proof/**",
        "bench/judges/**",
        "bench/budgets.toml",
    ] {
        assert!(scope.iter().any(|s| s == g), "{g}: {scope:?}");
    }
    // Matched as the merge matches them: `*` stays inside one directory.
    let set = |globs: &[String]| {
        let mut b = globset::GlobSetBuilder::new();
        for g in globs {
            b.add(globset::GlobBuilder::new(g).literal_separator(true).build().unwrap());
        }
        b.build().unwrap()
    };
    let scoped = set(&scope);
    for p in [
        "specialists/hired-later/canon/charter.md",
        "specialists/x/proof",
        "specialists/alpha",
        "specialists",
        "bench/judges/a.py",
    ] {
        assert!(scoped.is_match(p), "{p}");
    }
    for p in [
        "specialists/alpha/playbook/a.md",
        "specialists/canon/x.md",
        "src/core/a.rs",
        "tools/proof/a.py",
    ] {
        assert!(!scoped.is_match(p), "{p}");
    }
    for slice in ["DOC0-S1", "CORE0-S1"] {
        let (_, globs) = charter_exempt(&c, slice).unwrap();
        for g in globs.iter().filter(|g| !g.starts_with('!')) {
            assert!(scope.contains(g), "{g}: {scope:?}");
        }
    }
    let mut odd = team();
    odd.proof.instrument_paths = vec![" bench/x ".into(), "".into(), "@ops/x".into()];
    let scope = charter_scoped(&odd);
    assert!(scope.iter().any(|s| s == "bench/x"));
    assert!(!scope.iter().any(|s| s.is_empty() || s.starts_with("@ops/")));
}

/// A `PathScope` reads a path as `CharterScope` does (specialists §7.3 step 4, §7.7 lock 8): the trusted overlay of
/// the proof trees holds exactly the spellings the merge refuses.
#[test]
fn path_scope_reads_as_charter_scope() {
    let mut c = team();
    c.proof.instrument_paths = vec!["tools/proof/**".into()];
    let charter = CharterScope::of(&c).unwrap();
    let scope = PathScope::new(&charter_scoped(&c)).unwrap();
    for p in [
        "tools/proof/a.py",
        "TOOLS/Proof/a.py",
        "tools/proof./a.py",
        r"tools\proof\a.py",
        "tools/proof/a.py::$DATA",
        "SPECIA~1/x/proof/exam.toml",
        "specialists/x/Proof/golden/g.png",
        "src/a.rs",
        "tools/proofs/a.py",
    ] {
        assert_eq!(scope.holds(p), charter.holds(p), "{p}");
        assert_eq!(scope.reading(p), charter.reading(p), "{p}");
    }
    assert!(scope.holds("TOOLS/Proof/a.py") && !scope.holds("tools/proofs/a.py"));
    assert_eq!(windows_reading("tools/proof./A.py "), "tools/proof/A.py");
    assert_eq!(PathScope::new(&["ok/**", "bad/["]).unwrap_err(), "bad/[");
}
