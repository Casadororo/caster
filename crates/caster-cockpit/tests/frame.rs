//! The built `caster-cockpit` binary on a fixture repository: `--frame` draws the main states without a panic at the
//! two designed sizes, `--json` is one `caster.status/1` snapshot, and `--print` reads the same project.
//!
//! Every spawn starts from an empty environment (`env_clear`): the test runner's own variables, which may hold agent
//! markers or a credential, never reach it. It gets the system variables a Windows process needs, the fixture's
//! hermetic git environment, homes and data dirs under the fixture's scratch dir, and a user config there whose
//! Claude home is empty, whose CLI resolves to nothing and whose quota readers are off: no real session, credential
//! or network is read.

use caster_contracts::state::StatusSnapshot;
use caster_testkit::FixtureRepo;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Output;

/// The fixture `caster.toml`: two areas, an owner gate, the English locale.
const CONFIG: &str = "schema = 1\n\n[project]\nid = \"demo\"\nname = \"Demo\"\nmilestone = \"first light\"\n\n\
                      [gate]\nverify = \"echo verify\"\n\n\
                      [[owner_gates]]\nname = \"release-1\"\ncovers = [\"G1-*\"]\n\n\
                      [[areas]]\nname = \"core\"\ngroups = [\"G1\"]\n\n\
                      [[areas]]\nname = \"tools\"\ngroups = [\"G2\"]\n";

/// The variables a Windows process needs, and `PATH` for git.
const PASSED: &[&str] = &[
    "PATH",
    "SYSTEMROOT",
    "SystemRoot",
    "WINDIR",
    "SYSTEMDRIVE",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    "TMPDIR",
];

/// A path as text with forward slashes, for the TOML written here.
fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// A fixture repository with planned, briefed, merged and pushed slices, and the isolated machine around it.
struct World {
    repo: FixtureRepo,
    user_file: PathBuf,
}

impl World {
    fn new() -> Self {
        let repo = FixtureRepo::new("main")
            .config(CONFIG)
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
        Self { repo, user_file }
    }

    /// Runs the cockpit with `args` in the fixture's work tree, with the world's environment and nothing else.
    fn run(&self, args: &[&str]) -> Output {
        let s = self.repo.scratch();
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_caster-cockpit"));
        cmd.env_clear().current_dir(self.repo.root()).args(args);
        for k in PASSED {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        for (k, v) in self.repo.git_env().vars() {
            cmd.env(k, v);
        }
        let dir = |d: &str| -> OsString { s.join(d).into_os_string() };
        cmd.env("HOME", dir("home"))
            .env("USERPROFILE", dir("home"))
            .env("APPDATA", dir("appdata"))
            .env("LOCALAPPDATA", dir("localdata"))
            .env("XDG_CONFIG_HOME", dir("appdata"))
            .env("XDG_DATA_HOME", dir("localdata"))
            .env("CASTER_CONFIG", self.user_file.as_os_str())
            .env("NO_COLOR", "1");
        cmd.output().expect("the cockpit spawns")
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn cockpit_frame_draws_a_fixture_project() {
    let w = World::new();
    for (cols, rows) in [("160", "45"), ("120", "36"), ("90", "30")] {
        let out = w.run(&["--frame", cols, rows]);
        let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
        assert!(
            out.status.success(),
            "--frame {cols} {rows} failed\nstdout: {stdout}\nstderr: {stderr}"
        );
        assert!(!stderr.contains("panicked"), "{stderr}");
        assert!(
            stdout.contains("Demo → first light"),
            "the project and its milestone show:\n{stdout}"
        );
        if cols == "160" {
            // The rail's work part: the briefed slices by their short names, and one bar per configured area.
            assert!(stdout.contains("◆ S2   briefed"), "a briefed slice shows:\n{stdout}");
            assert!(
                stdout.contains("core ") && stdout.contains("tools "),
                "the areas show:\n{stdout}"
            );
        }
        let widest = stdout.lines().map(|l| l.chars().count()).max().unwrap_or(0);
        assert!(
            widest <= cols.parse::<usize>().unwrap(),
            "no line is wider than the frame: {widest}"
        );
    }
}

#[test]
fn cockpit_json_and_print_read_the_fixture_project() {
    let w = World::new();
    let out = w.run(&["--json"]);
    assert!(out.status.success(), "--json failed: {}", text(&out.stderr));
    let snap: StatusSnapshot = serde_json::from_slice(&out.stdout).expect("one caster.status/1 snapshot");
    let ids: Vec<&str> = snap.slices.iter().map(|s| s.id.as_str()).collect();
    for id in ["G1-S1", "G1-S2", "G2-S1"] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }

    let out = w.run(&["--print"]);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "--print failed: {}", text(&out.stderr));
    assert!(stdout.contains("G1-S2"), "{stdout}");
    assert!(
        !stdout.contains("old config"),
        "a user config exists, so the old one is never read:\n{stdout}"
    );
}
