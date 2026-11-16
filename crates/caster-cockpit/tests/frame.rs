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
        cmd.envs(caster_testkit::system_env());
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

#[test]
fn cockpit_reader_lays_out_an_asked_question() {
    let w = World::new();
    // The questions file as `caster ask add` writes it: the question, context and options on one line.
    let loc = caster_core::locale::resolve(&caster_contracts::config::ProjectConfig::default());
    let mut q = caster_contracts::owner::NewQuestion::default();
    q.title = "Retry policy".into();
    q.question = "How long should a failing call be retried before it is given up?".into();
    q.context = "Each retry costs one queue message.".into();
    for (k, t) in [
        ("a", "Exponential backoff, 8 attempts over 24 h"),
        ("b", "Every 15 minutes for 6 h"),
    ] {
        let mut o = caster_contracts::owner::QuestionOption::default();
        o.key = k.into();
        o.text = t.into();
        q.options.push(o);
    }
    q.default = Some("a".into());
    // A question that blocks a slice waits on the owner (one with a default alone waits for later).
    q.blocks = vec!["G1-S2".into()];
    let (file, _) = caster_formats::questions::add("", &q, &loc);
    let ops = w.repo.scratch().join("opsroot").join("demo");
    std::fs::create_dir_all(&ops).expect("create the ops dir");
    std::fs::write(ops.join("questions.md"), file).expect("write the questions file");

    let out = w.run(&["--frame", "120", "36"]);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "--frame failed: {}", text(&out.stderr));
    let reader: Vec<&str> = stdout
        .split("── the question reader")
        .nth(1)
        .unwrap_or_else(|| panic!("no reader frame:\n{stdout}"))
        .lines()
        .map(str::trim)
        .collect();
    let at = |line: &str| {
        reader
            .iter()
            .position(|l| *l == line)
            .unwrap_or_else(|| panic!("{line:?} is not a line of the reader:\n{}", reader.join("\n")))
    };
    let question = at("Question: How long should a failing call be retried before it is given up?");
    let context = at("Context: Each retry costs one queue message.");
    let options = at("Options:");
    assert!(question < context && context < options, "{}", reader.join("\n"));
    assert_eq!(reader[context - 1], "", "a paragraph each");
    assert_eq!(reader[options + 1], "(a) Exponential backoff, 8 attempts over 24 h");
    assert_eq!(reader[options + 2], "(b) Every 15 minutes for 6 h");
    let default = at("Default: a");
    assert_eq!(
        default,
        options + 4,
        "a blank row after the list: {}",
        reader.join("\n")
    );
    assert_eq!(reader[default + 1], "Blocks: G1-S2", "{}", reader.join("\n"));
    assert_eq!(at("Answer:"), default + 2, "{}", reader.join("\n"));
}
