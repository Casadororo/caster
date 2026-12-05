//! The acceptance harness (docs/design/acceptance.md) end to end through this package's xtask binary, at no quota:
//! `run --go --scripted` against the `fake-agents` engine beside it, with an empty script, on the `smoke` stage.
//!
//! The harness runs in a hermetic environment the test builds (`env_clear`): a temp home and temp dir, the
//! system's `PATH`, and `CLAUDECODE=1`, the marker of the agent session the harness is made for. Its record goes
//! to a temp worktree root, its project to `<temp>/caster-acceptance/<stamp>/project`.
//!
//! `cargo test --workspace` and `cargo test -p caster-engine` build the engine with `fake-agents` (its own
//! dev-dependency turns the feature on); `cargo build --workspace --bins` builds it without. With a plain engine
//! beside xtask, the test checks that `--scripted` refuses it and leaves no record; with a fake one, it runs the
//! whole path: a first invocation stopped at its deadline before the stage, a `--resume` that passes it, a
//! `--resume --rebin` refused under a fresh heartbeat and then recorded as a second build, `stop`, `report`, and
//! the watchdog acting on a stale heartbeat.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const MARKER: &[u8] = b"CASTER_ENGINE_FAKE_AGENTS";

fn xtask_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_xtask"))
}

fn engine_beside_xtask() -> PathBuf {
    xtask_bin()
        .parent()
        .unwrap()
        .join(format!("caster-engine{}", std::env::consts::EXE_SUFFIX))
}

fn is_fake(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|b| b.windows(MARKER.len()).any(|w| w == MARKER))
}

/// A temp world: the worktree root, a home and a temp dir.
struct World {
    _tmp: tempfile::TempDir,
    base: PathBuf,
}

impl World {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_path_buf();
        for d in ["root", "home", "temp"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        Self { _tmp: tmp, base }
    }

    fn root(&self) -> PathBuf {
        self.base.join("root")
    }

    /// The harness's environment: nothing of the test runner's but what a process needs to start.
    fn env(&self) -> Vec<(String, String)> {
        let mut vars: Vec<(String, String)> = ["PATH", "SYSTEMROOT", "COMSPEC", "PATHEXT"]
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| ((*k).to_string(), v)))
            .collect();
        let home = self.base.join("home").to_string_lossy().into_owned();
        let temp = self.base.join("temp").to_string_lossy().into_owned();
        for (k, v) in [
            ("HOME", home.clone()),
            ("USERPROFILE", home.clone()),
            ("APPDATA", home.clone()),
            ("LOCALAPPDATA", home),
            ("TEMP", temp.clone()),
            ("TMP", temp.clone()),
            ("TMPDIR", temp),
            ("CLAUDECODE", "1".to_string()),
        ] {
            vars.push((k.to_string(), v));
        }
        vars
    }

    fn xtask(&self, args: &[&str], extra: &[(&str, &str)]) -> Output {
        Command::new(xtask_bin())
            .args(args)
            .current_dir(self.root())
            .env_clear()
            .envs(self.env())
            .envs(extra.iter().copied())
            .output()
            .expect("xtask runs")
    }

    fn records(&self) -> Vec<PathBuf> {
        let dir = self.root().join("build").join("acceptance");
        let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        out.sort();
        out
    }
}

fn text(o: &Output) -> String {
    format!(
        "exit {:?}\n--- stdout\n{}\n--- stderr\n{}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn toml_of(path: &Path) -> toml::Table {
    toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn wait_for(what: &str, secs: u64, mut cond: impl FnMut() -> bool) {
    let start = Instant::now();
    while !cond() {
        assert!(
            start.elapsed() < Duration::from_secs(secs),
            "{what}: not within {secs} s"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn acceptance_harness_refuses_markers_projects_and_a_run_without_go() {
    let w = World::new();
    let plan = w.xtask(&["acceptance", "run"], &[]);
    assert_eq!(plan.status.code(), Some(2), "{}", text(&plan));
    assert!(String::from_utf8_lossy(&plan.stdout).contains("acceptance plan"));
    assert!(w.records().is_empty(), "without --go nothing is made");

    // An engine step's, a lane's or a sandbox's marker: refused.
    let root = w.root().to_string_lossy().into_owned();
    for (k, v) in [
        ("CASTER_ENGINE_STEP", "1"),
        ("CASTER_ROLE", "lane"),
        ("CASTER_SANDBOX", "1"),
    ] {
        let out = w.xtask(
            &["acceptance", "run", "--go", "--stages", "smoke", "--root", &root],
            &[(k, v)],
        );
        assert_eq!(out.status.code(), Some(2), "{k}: {}", text(&out));
        assert!(String::from_utf8_lossy(&out.stderr).contains(k), "{}", text(&out));
    }
    // --rebin copies a build into a run to resume, and only into one.
    let out = w.xtask(
        &[
            "acceptance",
            "run",
            "--go",
            "--rebin",
            "--stages",
            "smoke",
            "--root",
            &root,
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--resume"),
        "{}",
        text(&out)
    );
    // A worktree inside a caster project.
    std::fs::write(w.base.join("caster.toml"), "schema = 1\n").unwrap();
    let out = w.xtask(
        &["acceptance", "run", "--go", "--stages", "smoke", "--root", &root],
        &[],
    );
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("caster project"),
        "{}",
        text(&out)
    );
    assert!(w.records().is_empty(), "a refused run makes no record");
}

#[test]
fn acceptance_harness_runs_the_smoke_stage_scripted_end_to_end() {
    let w = World::new();
    let root = w.root().to_string_lossy().into_owned();
    let script = w.base.join("agents.json");
    std::fs::write(&script, "{\"steps\": []}\n").unwrap();
    let script = script.to_string_lossy().into_owned();
    let run = |extra: &[&str]| {
        let mut args = vec!["acceptance", "run", "--go", "--root", &root];
        args.extend_from_slice(extra);
        w.xtask(&args, &[])
    };

    if !is_fake(&engine_beside_xtask()) {
        // A plain engine: --scripted refuses it before anything is made.
        let out = run(&["--scripted", &script, "--stages", "smoke"]);
        assert_eq!(out.status.code(), Some(2), "{}", text(&out));
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("fake-agents"),
            "{}",
            text(&out)
        );
        assert!(w.records().is_empty());
        eprintln!("the engine beside xtask is not a fake-agents build: only the refusal was checked");
        return;
    }

    // The first invocation has no time: it makes the project, runs the canary, and stops before the stage.
    let first = run(&["--scripted", &script, "--stages", "smoke", "--hours", "0"]);
    assert_eq!(first.status.code(), Some(1), "{}", text(&first));
    let records = w.records();
    assert_eq!(records.len(), 1, "{records:?}");
    let dir = records[0].clone();
    let stamp = dir.file_name().unwrap().to_string_lossy().into_owned();
    let rec = toml_of(&dir.join("run.toml"));
    assert_eq!(
        rec["invocation"][0]["stop"].as_str(),
        Some("deadline"),
        "{}",
        text(&first)
    );
    assert_eq!(rec["project_created"].as_bool(), Some(true));
    assert_eq!(rec["scripted"].as_bool(), Some(true));
    let project = PathBuf::from(rec["project"].as_str().unwrap());
    assert!(
        project.starts_with(w.base.join("temp").join("caster-acceptance").join(&stamp)),
        "{}",
        project.display()
    );
    let nonce = std::fs::read_to_string(project.join(".git").join("caster-acceptance")).unwrap();
    assert_eq!(nonce.trim(), rec["nonce"].as_str().unwrap());
    for bin in ["xtask", "caster", "caster-engine"] {
        assert_eq!(rec["bins"][bin].as_str().map(str::len), Some(64), "{bin}");
    }
    let config = toml_of(&dir.join("config.toml"));
    assert!(config["claude"]["cli"].as_str().unwrap().contains("/bin/no-claude"));
    assert!(dir.join("plugin").join(".claude-plugin").join("plugin.json").is_file());

    // The resume passes the stage, from the copied binaries.
    let second = run(&["--resume", &stamp]);
    assert_eq!(second.status.code(), Some(0), "{}", text(&second));
    let report = toml_of(&dir.join("report.toml"));
    assert_eq!(report["run"]["stop"].as_str(), Some("done"), "{report:#?}");
    assert_eq!(report["run"]["invocations"].as_integer(), Some(2));
    let stage = &report["stage"].as_array().unwrap()[0];
    assert_eq!(stage["id"].as_str(), Some("smoke"));
    assert_eq!(stage["status"].as_str(), Some("passed"), "{stage:#?}");
    assert_eq!(stage["invocation"].as_integer(), Some(2));
    let canaries = report["canary"].as_array().unwrap();
    assert_eq!(
        canaries.len(),
        4,
        "a canary at the start and the end of each invocation"
    );
    for c in canaries {
        assert_eq!(c["ok"].as_bool(), Some(true), "{c:#?}");
        assert!(c["binary"].as_str().unwrap().contains("OWNER_ONLY"));
        assert!(c["caps"].as_str().unwrap().contains("CLAUDECODE"));
    }
    let acts = report["act"].as_array().unwrap();
    let ops: Vec<(&str, &str)> = acts
        .iter()
        .map(|a| (a["op"].as_str().unwrap(), a["card"].as_str().unwrap()))
        .collect();
    for want in ["attest-private", "hold", "engine.start", "ask.answer", "engine.stop"] {
        assert!(ops.iter().any(|(op, _)| *op == want), "{want}: {ops:?}");
    }
    assert!(
        ops.contains(&("ask.answer", "question Q1 (Smoke card)")),
        "the answer carries its card: {ops:?}"
    );
    assert_eq!(report["ledger"]["read"].as_bool(), Some(true));
    assert_eq!(
        report["ledger"]["owner_acts"].as_integer(),
        report["ledger"]["by_harness"].as_integer()
    );
    // The engine stopped; each invocation's watchdog saw its end.
    let ops_dir = dir.join("ops").join("smoke");
    assert!(
        !ops_dir.join("engine").join("engine.lock").exists(),
        "the engine stopped"
    );
    let watchdogs_ended = || {
        std::fs::read_to_string(dir.join("watchdog.log"))
            .unwrap_or_default()
            .matches("ended; done")
            .count()
    };
    wait_for("the watchdogs end", 20, || watchdogs_ended() >= 2);

    // `--rebin` copies this build into the run again: refused while a heartbeat is fresh, then recorded as a
    // second build beside the first, and the resume goes on from the new copy (its stage passed already).
    let before = toml_of(&dir.join("run.toml"));
    std::fs::write(
        dir.join("heartbeat"),
        format!("3 {}\n", chrono::Utc::now().to_rfc3339()),
    )
    .unwrap();
    let refused = run(&["--resume", &stamp, "--rebin"]);
    assert_eq!(refused.status.code(), Some(2), "{}", text(&refused));
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("fresh heartbeat"),
        "{}",
        text(&refused)
    );
    assert_eq!(
        toml_of(&dir.join("run.toml")),
        before,
        "a refused --rebin changes nothing"
    );
    std::fs::write(dir.join("heartbeat"), "2 done\n").unwrap();
    let rebinned = run(&["--resume", &stamp, "--rebin"]);
    assert_eq!(rebinned.status.code(), Some(0), "{}", text(&rebinned));
    let rec = toml_of(&dir.join("run.toml"));
    let builds = rec["binaries"].as_array().unwrap();
    assert_eq!(builds.len(), 2, "{rec:#?}");
    assert_eq!(builds[0]["n"].as_integer(), Some(1));
    assert_eq!(builds[0]["from_invocation"].as_integer(), Some(1));
    assert_eq!(builds[0]["bins"], before["bins"], "the first build is kept");
    assert_eq!(builds[1]["n"].as_integer(), Some(2));
    assert_eq!(builds[1]["from_invocation"].as_integer(), Some(3));
    assert_eq!(rec["bins"], builds[1]["bins"], "the run checks the new build");
    let report = toml_of(&dir.join("report.toml"));
    assert_eq!(report["run"]["stop"].as_str(), Some("done"), "{report:#?}");
    assert_eq!(report["run"]["invocations"].as_integer(), Some(3));
    assert_eq!(report["binaries"].as_array().map(Vec::len), Some(2));
    let stage = &report["stage"].as_array().unwrap()[0];
    assert_eq!(
        stage["build"].as_integer(),
        Some(1),
        "the stage passed on the first build: {stage:#?}"
    );
    wait_for("the third watchdog ends", 20, || watchdogs_ended() >= 3);

    // `stop` holds the project and stops the engine; `report` writes the report again.
    let stop = w.xtask(&["acceptance", "stop", &stamp, "--root", &root], &[]);
    assert_eq!(stop.status.code(), Some(0), "{}", text(&stop));
    let progress = std::fs::read_to_string(dir.join("progress.log")).unwrap();
    assert!(
        progress.contains("owner act hold for acceptance stop: ok"),
        "{progress}"
    );
    assert!(dir.join("stop-requested").is_file());

    // The watchdog acts on a heartbeat that stopped: it holds the project and stops the engine.
    std::fs::write(dir.join("heartbeat"), "3 2026-01-01T00:00:00+00:00\n").unwrap();
    let deadline = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let dog = w.xtask(
        &[
            "acceptance",
            "watchdog",
            "--record",
            &dir.to_string_lossy(),
            "--invocation",
            "3",
            "--deadline",
            &deadline,
            "--budget-usd",
            "30",
            "--every-secs",
            "1",
            "--stale-secs",
            "60",
        ],
        &[],
    );
    assert_eq!(dog.status.code(), Some(0), "{}", text(&dog));
    let progress = std::fs::read_to_string(dir.join("progress.log")).unwrap();
    assert!(
        progress.contains("watchdog: the harness's heartbeat stopped"),
        "{progress}"
    );
    assert!(progress.contains("owner act hold for watchdog: ok"), "{progress}");

    let again = w.xtask(&["acceptance", "report", &stamp, "--root", &root], &[]);
    assert_eq!(again.status.code(), Some(0), "{}", text(&again));
    let report = toml_of(&dir.join("report.toml"));
    let holds = report["ledger"]["act"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["act"].as_str() == Some("hold"))
        .count();
    assert!(holds >= 3, "the stage's, stop's and the watchdog's holds: {holds}");
    assert_eq!(
        report["ledger"]["owner_acts"].as_integer(),
        report["ledger"]["by_harness"].as_integer(),
        "every owner act in the ledger is the harness's"
    );
}
