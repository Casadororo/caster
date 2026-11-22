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
            "schema = 2\n[project]\nid = \"x\"\n[gate]\nverify = \"t\"\n",
            ErrorCode::ConfigSchemaNewer,
            "schema 2",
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
    c.schema = 2;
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
        ("CFG010", "guard.protected_paths"),
        ("CFG011", "lane.max_parallel"),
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
        ["process/briefs/**"],
        "@ops and unknown keys are dropped"
    );
}
