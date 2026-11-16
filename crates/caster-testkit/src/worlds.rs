//! Fixture worlds shared by several crates' tests.
//!
//! [`status_demo`] is the cockpit's golden world (`crates/caster-cockpit/tests/frame.rs`, `World`), copied unchanged
//! for the desktop app's tests (docs/design/app.md §6.1): the demo `caster.toml` with two areas and an owner gate,
//! slices G1-S1 to G2-S1 planned, briefed, merged and pushed, and an isolated machine around it with an empty Claude
//! home, a Claude CLI that resolves to nothing and quotas off. The cockpit keeps its own copy.

use crate::FixtureRepo;
use caster_op::EnvFacts;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The fixture `caster.toml`: two areas, an owner gate, the English locale.
pub const STATUS_DEMO_CONFIG: &str = "schema = 1\n\n[project]\nid = \"demo\"\nname = \"Demo\"\nmilestone = \"first light\"\n\n\
                                      [gate]\nverify = \"echo verify\"\n\n\
                                      [[owner_gates]]\nname = \"release-1\"\ncovers = [\"G1-*\"]\n\n\
                                      [[areas]]\nname = \"core\"\ngroups = [\"G1\"]\n\n\
                                      [[areas]]\nname = \"tools\"\ngroups = [\"G2\"]\n";

/// A path as text with forward slashes, for the TOML written here.
fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// A fixture repository with planned, briefed, merged and pushed slices, and the isolated machine around it.
pub struct StatusDemo {
    pub repo: FixtureRepo,
    /// The user config (`CASTER_CONFIG`): the Claude home and the ops root under the scratch dir, quotas off.
    pub user_file: PathBuf,
}

/// The cockpit's golden world.
pub fn status_demo() -> StatusDemo {
    let repo = FixtureRepo::new("main")
        .config(STATUS_DEMO_CONFIG)
        .plan("G1", &["G1-S1", "G1-S2", "G1-S3"])
        .plan("G2", &["G2-S1"])
        .brief("G1-S1")
        .lane("G1-S1", &[("src/a.txt", "a\n")])
        .merge("G1-S1")
        .push()
        .brief("G1-S2")
        .brief("G2-S1");
    let s = repo.scratch().to_path_buf();
    for d in ["home", "appdata", "localdata", "agent", "opsroot", "userconf"] {
        std::fs::create_dir_all(s.join(d)).unwrap_or_else(|e| panic!("create {d}: {e}"));
    }
    let user_file = s.join("userconf").join("config.toml");
    let text = format!(
        "schema = 1\n\n[claude]\nhome = '{}'\ncli = 'caster-test-no-claude'\n\n[ops]\nroot = '{}'\n\n\
         [quota]\nclaude = false\n",
        fwd(&s.join("agent")),
        fwd(&s.join("opsroot")),
    );
    std::fs::write(&user_file, text).expect("write the user config");
    StatusDemo { repo, user_file }
}

impl StatusDemo {
    /// The main checkout's work tree.
    pub fn root(&self) -> &Path {
        self.repo.root()
    }

    /// The scratch dir that holds the world's homes, data dirs and user config.
    pub fn scratch(&self) -> &Path {
        self.repo.scratch()
    }

    /// The world's environment: homes and data dirs under the scratch dir, the user config, `NO_COLOR`, and the
    /// fixture's hermetic git variables. Nothing of the test runner's own environment.
    pub fn vars(&self) -> Vec<(String, OsString)> {
        let s = self.repo.scratch();
        let dir = |d: &str| -> OsString { s.join(d).into_os_string() };
        let mut v: Vec<(String, OsString)> = vec![
            ("HOME".into(), dir("home")),
            ("USERPROFILE".into(), dir("home")),
            ("APPDATA".into(), dir("appdata")),
            ("LOCALAPPDATA".into(), dir("localdata")),
            ("XDG_CONFIG_HOME".into(), dir("appdata")),
            ("XDG_DATA_HOME".into(), dir("localdata")),
            ("CASTER_CONFIG".into(), self.user_file.clone().into_os_string()),
            ("NO_COLOR".into(), "1".into()),
        ];
        v.extend(self.repo.git_env().vars().iter().cloned());
        v
    }

    /// [`StatusDemo::vars`] as environment facts with no terminal, for an in-process context.
    pub fn env_facts(&self) -> EnvFacts {
        let vars: BTreeMap<String, String> = self
            .vars()
            .into_iter()
            .map(|(k, v)| (k, v.to_string_lossy().into_owned()))
            .collect();
        EnvFacts::from_vars(vars, false, false)
    }

    /// Lists this repository in the user config as `[projects.<id>]`, with any extra entries (`(id, repo)`), for
    /// tests of the project list.
    pub fn list_projects(&self, extra: &[(&str, &Path)]) {
        let mut text = std::fs::read_to_string(&self.user_file).expect("read the user config");
        text.push_str(&format!("\n[projects.demo]\nrepo = '{}'\n", fwd(self.root())));
        for (id, repo) in extra {
            text.push_str(&format!("\n[projects.{id}]\nrepo = '{}'\n", fwd(repo)));
        }
        std::fs::write(&self.user_file, text).expect("write the user config");
    }
}
