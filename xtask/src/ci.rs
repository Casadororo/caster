//! `xtask ci`: caster's whole local CI in one run (architecture §18). The repository has no hosted CI: the
//! commit gate (`scripts/gate.sh --commit`) runs on each commit, the full gate (`scripts/gate.sh`) before each
//! push, and `xtask ci` before a release or a push that changes packaging, the book or the dependencies.
//! CONTRIBUTING.md maps every check of the former hosted workflows to its step here.
//!
//! The steps run in order, each even when an earlier one failed (`--fail-fast` stops at the first failure), and
//! a summary table ends the run: each step with its result, its time and its command. A step that needs a tool
//! this machine lacks (the `rust-version` toolchain, mdbook, lychee, the Claude Code CLI, cargo-deny,
//! cargo-audit, cargo-machete, cargo-mutants) prints `skipped: <tool> not installed` and does not fail the run.
//! Tools are found on `PATH` without being run. The exit code is 0 when no step failed and 1 when one did.
//! `--plan` prints the steps, each with what it runs or why it is skipped, and runs nothing. `--only <step>`
//! (repeatable) runs just the named steps, for example `--nightly --only hook-latency`.
//!
//! The desktop app's steps come after the others (docs/design/app.md §5.6): `app-gen` (no Node), `app-npm`,
//! `app-check`, `app-test`, `app-build`, `app-clippy`, `app-cargo-test`, `app-deny`, `app-audit` and `app-smoke`.
//! Without Node every step that needs it prints `skipped: node not installed`, like the other optional tools.
//!
//! `--nightly` adds what the nightly workflow ran: cargo-mutants on caster-policy (a score of 90 % or more),
//! caster-formats and caster-state, and the release-mode spawned-hook latency test, whose best p95 is appended
//! to `build/ci/hook-latency.tsv` with the time and the commit.
//!
//! On Windows a running executable cannot be replaced, and every build or test step that includes xtask relinks
//! `<target>/debug/xtask.exe`, the file `cargo run` started. `ci` therefore first moves its own executable to
//! `<target>/xtask-ci/` (Windows allows renaming a running executable), and the next run removes it.

use crate::util::{
    EXIT_FINDINGS, cargo_program, find_on_path, human_duration, is_within, root_or_default, sh_program, target_dir,
};
use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

/// The cargo features that compile the credential tests (architecture §17); the gate's test step uses them too.
pub const CANARY_FEATURES: &str = "caster-claude/canary-endpoint";
/// The dir under the target dir that `ci` moves its running executable to on Windows.
pub const RELOCATED_DIR: &str = "xtask-ci";
/// The dir, relative to the root, of the files `ci` keeps between runs (gitignored with `build/`).
pub const CI_DIR: &str = "build/ci";
/// The release hook-latency trend, under [`CI_DIR`].
pub const LATENCY_TREND: &str = "hook-latency.tsv";
/// The crates `--nightly` mutation-tests, each with its minimum score: caught mutants over caught plus missed,
/// in percent.
pub const MUTANTS: &[(&str, u32)] = &[("caster-policy", 90), ("caster-formats", 0), ("caster-state", 0)];
/// The optional programs, found on `PATH`: each step that needs one is skipped without it.
pub const OPTIONAL: &[&str] = &[
    "mdbook",
    "lychee",
    "claude",
    "cargo-deny",
    "cargo-audit",
    "cargo-machete",
    "cargo-mutants",
];

#[derive(Debug, Clone, Default, clap::Args)]
pub struct CiArgs {
    /// Also run what the nightly workflow ran: mutation testing and the release hook-latency trend.
    #[arg(long)]
    pub nightly: bool,
    /// Print the steps, each with what it runs or why it is skipped, and run nothing.
    #[arg(long)]
    pub plan: bool,
    /// Stop at the first failing step.
    #[arg(long)]
    pub fail_fast: bool,
    /// Run only this step (repeatable), by its name in `--plan`; for example `--nightly --only hook-latency`.
    #[arg(long, value_name = "STEP")]
    pub only: Vec<String>,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// What this machine has of the tools the steps need.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    /// The workspace's `rust-version` (`[workspace.package]` of the root manifest).
    pub rust_version: String,
    /// The installed rustup toolchain of that version, by its rustup name.
    pub msrv: Option<String>,
    /// The [`OPTIONAL`] programs found.
    pub found: BTreeSet<String>,
    /// The POSIX shell for the scripts.
    pub sh: Option<PathBuf>,
    /// Node and npm, for the desktop app's steps.
    pub node: Option<crate::app::Node>,
}

impl Tools {
    /// Finds the tools on this machine: the programs on `PATH` (and, for cargo subcommands, in the cargo home),
    /// the MSRV toolchain in `rustup toolchain list`, and a POSIX shell. Nothing found is run, except `rustup`.
    pub fn probe(root: &Path) -> Self {
        let rust_version = workspace_rust_version(root).unwrap_or_default();
        let msrv = Command::new("rustup")
            .args(["toolchain", "list"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| msrv_toolchain(&String::from_utf8_lossy(&o.stdout), &rust_version));
        let cargo_bin = std::env::var_os("CARGO_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .or_else(|| std::env::var_os("HOME"))
                    .map(|h| PathBuf::from(h).join(".cargo"))
            })
            .map(|h| h.join("bin"));
        let found = OPTIONAL
            .iter()
            .filter(|name| {
                find_on_path(name).is_some()
                    || (name.starts_with("cargo-")
                        && cargo_bin
                            .as_ref()
                            .is_some_and(|d| d.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)).is_file()))
            })
            .map(|n| (*n).to_string())
            .collect();
        Self {
            rust_version,
            msrv,
            found,
            sh: sh_program(),
            node: crate::app::node(),
        }
    }

    fn has(&self, name: &str) -> bool {
        self.found.contains(name)
    }
}

/// `[workspace.package] rust-version` of the root manifest.
pub fn workspace_rust_version(root: &Path) -> Result<String> {
    let path = root.join("Cargo.toml");
    let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
    let t: toml::Table = toml::from_str(&text).with_context(|| format!("cannot parse {}", path.display()))?;
    t.get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("rust-version"))
        .and_then(toml::Value::as_str)
        .map(str::to_string)
        .context("the root Cargo.toml has no [workspace.package] rust-version")
}

/// The rustup toolchain of `version` in the output of `rustup toolchain list`: a toolchain whose channel is the
/// version itself (`1.95-<host>`) or a patch release of it (`1.95.0-<host>`), by its full name.
pub fn msrv_toolchain(list: &str, version: &str) -> Option<String> {
    if version.is_empty() {
        return None;
    }
    list.lines()
        .filter_map(|l| l.split_whitespace().next())
        .find(|name| {
            let channel = name.split('-').next().unwrap_or_default();
            channel == version
                || channel
                    .strip_prefix(version)
                    .and_then(|rest| rest.strip_prefix('.'))
                    .is_some_and(|patch| !patch.is_empty() && patch.chars().all(|c| c.is_ascii_digit()))
        })
        .map(str::to_string)
}

/// How a step runs.
enum Action {
    /// A program, in the root, with extra variables, after creating some dirs.
    Program {
        program: PathBuf,
        args: Vec<String>,
        env: Vec<(String, String)>,
        dirs: Vec<PathBuf>,
    },
    /// An xtask command, in this process.
    Xtask(fn(&Path) -> ExitCode),
    /// cargo-mutants on one crate, then its score against a minimum.
    Mutants {
        krate: &'static str,
        min_score: u32,
        out: PathBuf,
    },
    /// The release hook-latency test, its best p95 appended to the trend file.
    Latency { trend: PathBuf },
}

/// One step of the run.
pub struct Step {
    /// A short name, for the log and the summary.
    pub name: String,
    /// The command as a person would type it.
    pub shown: String,
    /// Why the step does not run (`<tool> not installed`), or `None` when it runs.
    pub skip: Option<String>,
    action: Action,
}

/// The variable that makes insta fail on a new or changed snapshot instead of writing it (build plan §1.6).
const CI_TRUE: &[(&str, &str)] = &[("CI", "true")];

fn program_step(name: &str, program: impl Into<PathBuf>, shown_program: &str, args: &[&str]) -> Step {
    let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
    Step {
        name: name.to_string(),
        shown: format!("{shown_program} {}", args.join(" ")),
        skip: None,
        action: Action::Program {
            program: program.into(),
            args,
            env: Vec::new(),
            dirs: Vec::new(),
        },
    }
}

fn cargo_step(name: &str, args: &[&str]) -> Step {
    program_step(name, cargo_program(), "cargo", args)
}

fn xtask_step(name: &str, shown: &str, run: fn(&Path) -> ExitCode) -> Step {
    Step {
        name: name.to_string(),
        shown: shown.to_string(),
        skip: None,
        action: Action::Xtask(run),
    }
}

impl Step {
    fn with_env(mut self, vars: &[(&str, &str)]) -> Self {
        if let Action::Program { env, .. } = &mut self.action {
            env.extend(vars.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())));
        }
        self
    }

    fn with_env_path(mut self, key: &str, value: &Path) -> Self {
        if let Action::Program { env, .. } = &mut self.action {
            env.push((key.to_string(), value.display().to_string()));
        }
        self
    }

    fn with_dir(mut self, dir: PathBuf) -> Self {
        if let Action::Program { dirs, .. } = &mut self.action {
            dirs.push(dir);
        }
        self
    }

    /// Skips the step unless `present`, naming the missing `tool`.
    fn needs(mut self, present: bool, tool: &str) -> Self {
        if !present {
            self.skip = Some(format!("{tool} not installed"));
        }
        self
    }
}

fn run_check(root: &Path) -> ExitCode {
    crate::check::run(&crate::check::CheckArgs {
        root: Some(root.to_path_buf()),
        ..Default::default()
    })
}

fn run_guard_scan(root: &Path) -> ExitCode {
    crate::guard_scan::run(&crate::guard_scan::GuardScanArgs {
        root: Some(root.to_path_buf()),
        ..Default::default()
    })
}

fn run_reference(root: &Path) -> ExitCode {
    crate::reference::run(&crate::reference::ReferenceArgs {
        check: true,
        root: Some(root.to_path_buf()),
        ..Default::default()
    })
}

fn run_screenshots(root: &Path) -> ExitCode {
    crate::screenshots::run(&crate::screenshots::ScreenshotsArgs {
        check: true,
        root: Some(root.to_path_buf()),
    })
}

/// The steps of a run, in order, each marked skipped when its tool is missing.
pub fn steps(root: &Path, args: &CiArgs, tools: &Tools) -> Vec<Step> {
    let target = target_dir(root);
    let ci_dir = root.join(CI_DIR);
    let sh = tools.sh.clone().unwrap_or_else(|| PathBuf::from("sh"));
    let msrv_target = target.join("msrv");
    let msrv = tools.msrv.clone().unwrap_or_else(|| tools.rust_version.clone());
    let msrv_tool = format!("the Rust {} toolchain", tools.rust_version);
    let rustup = |name: &str, cargo_args: &[&str]| {
        let mut a = vec!["run", msrv.as_str(), "cargo"];
        a.extend_from_slice(cargo_args);
        program_step(name, "rustup", "rustup", &a)
            .with_env_path("CARGO_TARGET_DIR", &msrv_target)
            .needs(tools.msrv.is_some(), &msrv_tool)
    };
    let quickstart_bins = target.join("debug");
    let claude_home = ci_dir.join("claude-home");
    let mut v = vec![
        cargo_step("fmt", &["fmt", "--all", "--", "--check"]),
        cargo_step(
            "clippy",
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--locked",
                "--",
                "-D",
                "warnings",
            ],
        ),
        cargo_step("build", &["build", "--workspace", "--bins", "--locked"]),
        cargo_step(
            "test",
            &[
                "test",
                "--workspace",
                "--locked",
                "--features",
                CANARY_FEATURES,
                "--tests",
            ],
        )
        .with_env(CI_TRUE),
        cargo_step(
            "doctest",
            &[
                "test",
                "--doc",
                "--workspace",
                "--locked",
                "--features",
                CANARY_FEATURES,
            ],
        )
        .with_env(CI_TRUE),
        xtask_step("check", "xtask check", run_check),
        xtask_step("guard-scan", "xtask guard-scan", run_guard_scan),
        xtask_step("reference", "xtask reference --check", run_reference),
        xtask_step("screenshots", "xtask screenshots --check", run_screenshots)
            .needs(tools.sh.is_some(), "sh (Git Bash on Windows)"),
        {
            let bins = quickstart_bins.display().to_string();
            program_step(
                "quickstart",
                sh,
                "sh",
                &["scripts/readme-quickstart.sh", "README.md", bins.as_str()],
            )
            .needs(tools.sh.is_some(), "sh (Git Bash on Windows)")
        },
        rustup("msrv-build", &["build", "--workspace", "--bins", "--locked"]),
        rustup(
            "msrv-test",
            &["test", "--workspace", "--locked", "--features", CANARY_FEATURES],
        )
        .with_env(CI_TRUE),
        program_step("book", "mdbook", "mdbook", &["build", "docs"]).needs(tools.has("mdbook"), "mdbook"),
        program_step(
            "links",
            "lychee",
            "lychee",
            &[
                "--offline",
                "--no-progress",
                "--include-fragments",
                "docs/src/**/*.md",
                "methodology/**/*.md",
                "README.md",
                "README.ai.md",
            ],
        )
        .needs(tools.has("lychee"), "lychee"),
        program_step(
            "plugin-validate",
            "claude",
            "claude",
            &["plugin", "validate", ".", "--strict"],
        )
        .with_env_path("CLAUDE_CONFIG_DIR", &claude_home.join(".claude"))
        .with_env_path("HOME", &claude_home)
        .with_env_path("USERPROFILE", &claude_home)
        .with_dir(claude_home.join(".claude"))
        .needs(tools.has("claude"), "the Claude Code CLI (claude)"),
        cargo_step("deny", &["deny", "--locked", "check"]).needs(tools.has("cargo-deny"), "cargo-deny"),
        cargo_step("audit", &["audit", "--deny", "warnings"]).needs(tools.has("cargo-audit"), "cargo-audit"),
        cargo_step("machete", &["machete"]).needs(tools.has("cargo-machete"), "cargo-machete"),
    ];
    v.extend(app_steps(root, tools));
    if args.nightly {
        for &(krate, min_score) in MUTANTS {
            let out = target.join("mutants").join(krate);
            v.push(
                Step {
                    name: format!("mutants-{krate}"),
                    shown: format!(
                        "cargo mutants -p {krate} --no-shuffle -o {} -- --locked (score {min_score} % or more)",
                        out.display()
                    ),
                    skip: None,
                    action: Action::Mutants { krate, min_score, out },
                }
                .needs(tools.has("cargo-mutants"), "cargo-mutants"),
            );
        }
        let trend = ci_dir.join(LATENCY_TREND);
        v.push(Step {
            name: "hook-latency".to_string(),
            shown: format!(
                "cargo test -p caster --release --locked --test hook_latency -- --nocapture (p95 to {CI_DIR}/{LATENCY_TREND})"
            ),
            skip: None,
            action: Action::Latency { trend },
        });
    }
    v
}

fn run_app_gen(root: &Path) -> ExitCode {
    crate::app::run(&crate::app::AppArgs {
        cmd: crate::app::AppCmd::Gen { check: true },
        root: Some(root.to_path_buf()),
    })
}

/// The desktop app's steps (docs/design/app.md §5.6), each Node step skipped with its reason without Node.
pub fn app_steps(root: &Path, tools: &Tools) -> Vec<Step> {
    let has_node = tools.node.is_some();
    let npm = tools
        .node
        .as_ref()
        .map_or_else(|| PathBuf::from("npm"), |n| n.npm.clone());
    let app_cargo = |name: &str, sub: &str, rest: &[&str]| {
        let args = crate::app::app_cargo_args(root, sub, rest);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        cargo_step(name, &refs)
    };
    vec![
        xtask_step("app-gen", "xtask app gen --check", run_app_gen),
        xtask_step(
            "app-npm",
            "npm ci (when app/package-lock.json changed)",
            crate::app::ci_npm,
        )
        .needs(has_node, "node"),
        program_step("app-check", npm.clone(), "npm", &["--prefix", "app", "run", "check"]).needs(has_node, "node"),
        program_step("app-test", npm, "npm", &["--prefix", "app", "test"]).needs(has_node, "node"),
        xtask_step(
            "app-build",
            "xtask app build --release (custom-protocol)",
            crate::app::ci_build,
        )
        .needs(has_node, "node"),
        app_cargo("app-clippy", "clippy", &["--all-targets", "--", "-D", "warnings"]).needs(has_node, "node"),
        app_cargo("app-cargo-test", "test", &[])
            .with_env(CI_TRUE)
            .needs(has_node, "node"),
        cargo_step("app-deny", crate::app::APP_DENY_ARGS).needs(tools.has("cargo-deny"), "cargo-deny"),
        cargo_step("app-audit", &["audit", "-f", crate::app::APP_LOCK]).needs(tools.has("cargo-audit"), "cargo-audit"),
        xtask_step(
            "app-smoke",
            "xtask app smoke (interactive desktop)",
            crate::app::ci_smoke,
        )
        .needs(has_node, "node"),
    ]
}

/// The steps named in `only`, in run order; all of them when `only` is empty. A name that is not a step of
/// this run (a nightly step without `--nightly`, a typo) is an error, so that nothing passes by running nothing.
pub fn select(steps: Vec<Step>, only: &[String]) -> Result<Vec<Step>> {
    if only.is_empty() {
        return Ok(steps);
    }
    let unknown: Vec<&str> = only
        .iter()
        .filter(|n| !steps.iter().any(|s| &s.name == *n))
        .map(String::as_str)
        .collect();
    if !unknown.is_empty() {
        bail!(
            "no step named {} in this run (see --plan; the nightly steps need --nightly)",
            unknown.join(", ")
        );
    }
    Ok(steps.into_iter().filter(|s| only.contains(&s.name)).collect())
}

/// Where `ci` moves its own executable on Windows, when `exe` lives in `target` (the dir its steps build into):
/// `<target>/xtask-ci/xtask-<pid>.exe`. Windows lets a running executable be renamed, not replaced, and every
/// cargo build that includes xtask relinks `<target>/debug/xtask.exe`. `None` on other systems, outside
/// `target`, and when it already runs from there.
pub fn aside_path(exe: &Path, target: &Path, windows: bool, pid: u32) -> Option<PathBuf> {
    if !windows || !is_within(exe, target) {
        return None;
    }
    let dir = target.join(RELOCATED_DIR);
    if exe.parent().is_some_and(|p| is_within(p, &dir)) {
        return None;
    }
    let stem = exe.file_stem()?.to_string_lossy();
    let ext = exe
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    Some(dir.join(format!("{stem}-{pid}{ext}")))
}

/// Moves this running xtask to `aside`, after removing what earlier runs left there (a file still running
/// stays). A failure is reported and the run goes on: the build steps then fail to relink xtask.
fn move_aside(exe: &Path, aside: &Path) {
    let result = (|| -> Result<()> {
        let dir = aside.parent().context("the aside path has no dir")?;
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let _ = std::fs::remove_file(e.path());
        }
        std::fs::rename(exe, aside).with_context(|| format!("cannot move {} to {}", exe.display(), aside.display()))
    })();
    match result {
        Ok(()) => println!(
            "ci: moved the running xtask to {}, so that the build steps can relink {}",
            aside.display(),
            exe.display()
        ),
        Err(e) => eprintln!("ci: warning: {e:#}; a step that relinks xtask will fail"),
    }
}

/// The result of one step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed(String),
    Skipped(String),
    /// Not reached: `--fail-fast` stopped the run before it.
    NotRun,
}

/// Runs `program args` in `root`, its output going to this process's; `Ok(())` on exit 0.
fn spawn(root: &Path, program: &Path, args: &[String], env: &[(String, String)]) -> Result<()> {
    let mut cmd = Command::new(program);
    cmd.current_dir(root).args(args);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let status = cmd
        .status()
        .with_context(|| format!("cannot run {}", program.display()))?;
    if !status.success() {
        bail!("{status}");
    }
    Ok(())
}

/// Caught and missed mutants in a cargo-mutants `outcomes.json`, and the score: caught over caught plus missed,
/// in percent (100 when there are neither).
pub fn mutants_score(outcomes: &serde_json::Value) -> (usize, usize, u32) {
    let count = |summary: &str| {
        outcomes["outcomes"]
            .as_array()
            .map_or(0, |a| a.iter().filter(|o| o["summary"] == summary).count())
    };
    let (caught, missed) = (count("CaughtMutant"), count("MissedMutant"));
    let total = caught + missed;
    let score = (caught * 100)
        .checked_div(total)
        .map_or(100, |s| u32::try_from(s).unwrap_or(100));
    (caught, missed, score)
}

fn run_mutants(root: &Path, krate: &str, min_score: u32, out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("cannot create {}", out.display()))?;
    let args: Vec<String> = ["mutants", "-p", krate, "--no-shuffle", "-o"]
        .iter()
        .map(|s| (*s).to_string())
        .chain([out.display().to_string(), "--".into(), "--locked".into()])
        .collect();
    // cargo-mutants exits non-zero when a mutant is missed; the score below decides.
    if let Err(e) = spawn(root, &cargo_program(), &args, &[]) {
        println!("ci: cargo mutants -p {krate}: {e:#}");
    }
    let path = out.join("mutants.out").join("outcomes.json");
    let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
    let json: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("cannot parse {}", path.display()))?;
    let (caught, missed, score) = mutants_score(&json);
    println!("ci: {krate}: caught {caught}, missed {missed}, score {score} % (minimum {min_score} %)");
    if score < min_score {
        bail!("score {score} % is under {min_score} %");
    }
    Ok(())
}

/// The p95 values, in milliseconds, of the hook-latency test's rounds in its output.
pub fn latency_p95s(output: &str) -> Vec<u64> {
    let re = regex::Regex::new(r"p95 (\d+) ms").expect("a valid pattern");
    re.captures_iter(output).filter_map(|c| c[1].parse().ok()).collect()
}

/// One trend line: the UTC time, the commit and the best p95 (`unknown` when none was printed).
pub fn trend_line(utc: &str, commit: &str, p95s: &[u64]) -> String {
    let best = p95s.iter().min().map_or_else(|| "unknown".to_string(), u64::to_string);
    format!("{utc}\t{commit}\t{best}\n")
}

fn run_latency(root: &Path, trend: &Path) -> Result<()> {
    let mut cmd = Command::new(cargo_program());
    cmd.current_dir(root).args([
        "test",
        "-p",
        "caster",
        "--release",
        "--locked",
        "--test",
        "hook_latency",
        "--",
        "--nocapture",
    ]);
    let out = cmd.output().context("cannot run cargo test")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    print!("{stdout}");
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    let commit = Command::new("git")
        .current_dir(root)
        .args(["rev-parse", "--short=8", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map_or_else(
            || "unknown".to_string(),
            |o| String::from_utf8_lossy(&o.stdout).trim().to_string(),
        );
    let utc = chrono::Utc::now().format("%Y-%m-%dT%H:%MZ").to_string();
    let line = trend_line(&utc, &commit, &latency_p95s(&stdout));
    if let Some(dir) = trend.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    }
    let mut text = crate::util::read_optional(trend)?.unwrap_or_else(|| "# utc\tcommit\tp95_ms\n".to_string());
    text.push_str(&line);
    std::fs::write(trend, &text).with_context(|| format!("cannot write {}", trend.display()))?;
    println!("ci: the last entries of {}:", trend.display());
    let lines: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
    for l in &lines[lines.len().saturating_sub(10)..] {
        println!("  {l}");
    }
    if !out.status.success() {
        bail!("the latency test failed ({})", out.status);
    }
    Ok(())
}

fn run_step(root: &Path, step: &Step) -> Outcome {
    let result = match &step.action {
        Action::Program {
            program,
            args,
            env,
            dirs,
        } => dirs
            .iter()
            .try_for_each(|d| std::fs::create_dir_all(d).with_context(|| format!("cannot create {}", d.display())))
            .and_then(|()| spawn(root, program, args, env)),
        Action::Xtask(run) => {
            if run(root) == ExitCode::SUCCESS {
                Ok(())
            } else {
                Err(anyhow::anyhow!("findings, or it could not run"))
            }
        }
        Action::Mutants { krate, min_score, out } => run_mutants(root, krate, *min_score, out),
        Action::Latency { trend } => run_latency(root, trend),
    };
    match result {
        Ok(()) => Outcome::Passed,
        Err(e) => Outcome::Failed(format!("{e:#}")),
    }
}

/// The summary table: a header, then one row per step.
pub fn summary(rows: &[(&Step, &Outcome, Option<Duration>)]) -> String {
    let name_w = rows.iter().map(|(s, _, _)| s.name.len()).max().unwrap_or(4).max(4);
    let mut out = format!("  {:<name_w$}  {:<7}  {:>7}  command\n", "step", "result", "time");
    for (step, outcome, took) in rows {
        let (result, detail) = match outcome {
            Outcome::Passed => ("ok", step.shown.clone()),
            Outcome::Failed(why) => ("FAILED", format!("{}  ({why})", step.shown)),
            Outcome::Skipped(why) => ("skipped", format!("skipped: {why}")),
            Outcome::NotRun => ("not run", step.shown.clone()),
        };
        let time = took.map_or_else(|| "-".to_string(), human_duration);
        out.push_str(&format!("  {:<name_w$}  {result:<7}  {time:>7}  {detail}\n", step.name));
    }
    out
}

pub fn run(args: &CiArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    if !args.plan
        && let Ok(exe) = std::env::current_exe()
        && let Some(aside) = aside_path(&exe, &target_dir(&root), cfg!(windows), std::process::id())
    {
        move_aside(&exe, &aside);
    }
    let tools = Tools::probe(&root);
    let steps = match select(steps(&root, args, &tools), &args.only) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("ci: {e:#}");
            return ExitCode::from(crate::util::EXIT_ERROR);
        }
    };
    if args.plan {
        let w = steps.iter().map(|s| s.name.len()).max().unwrap_or(0);
        for s in &steps {
            match &s.skip {
                Some(why) => println!("{:<w$}  skipped: {why}", s.name),
                None => println!("{:<w$}  {}", s.name, s.shown),
            }
        }
        return ExitCode::SUCCESS;
    }
    let started = Instant::now();
    let mut results: Vec<(Outcome, Option<Duration>)> = Vec::new();
    let mut stop = false;
    for step in &steps {
        if stop {
            results.push((Outcome::NotRun, None));
            continue;
        }
        if let Some(why) = &step.skip {
            println!("== {}: skipped: {why}", step.name);
            results.push((Outcome::Skipped(why.clone()), None));
            continue;
        }
        println!("== {}: {}", step.name, step.shown);
        let t = Instant::now();
        let outcome = run_step(&root, step);
        if let Outcome::Failed(why) = &outcome {
            println!("== {}: FAILED: {why}", step.name);
            stop = args.fail_fast;
        }
        results.push((outcome, Some(t.elapsed())));
    }
    let rows: Vec<(&Step, &Outcome, Option<Duration>)> =
        steps.iter().zip(&results).map(|(s, (o, d))| (s, o, *d)).collect();
    let count = |f: fn(&Outcome) -> bool| results.iter().filter(|(o, _)| f(o)).count();
    let failed = count(|o| matches!(o, Outcome::Failed(_)));
    println!("\nci: summary");
    print!("{}", summary(&rows));
    println!(
        "ci: {} passed, {failed} failed, {} skipped{} in {}",
        count(|o| *o == Outcome::Passed),
        count(|o| matches!(o, Outcome::Skipped(_))),
        match count(|o| *o == Outcome::NotRun) {
            0 => String::new(),
            n => format!(", {n} not run"),
        },
        human_duration(started.elapsed())
    );
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(EXIT_FINDINGS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(steps: &[Step]) -> Vec<&str> {
        steps.iter().map(|s| s.name.as_str()).collect()
    }

    fn everything() -> Tools {
        Tools {
            rust_version: "1.95".into(),
            msrv: Some("1.95-x86_64-pc-windows-msvc".into()),
            found: OPTIONAL.iter().map(|s| (*s).to_string()).collect(),
            sh: Some(PathBuf::from("sh")),
            node: Some(crate::app::Node {
                node: PathBuf::from("node"),
                npm: PathBuf::from("npm.cmd"),
            }),
        }
    }

    /// The desktop app's steps, in order (docs/design/app.md §5.6).
    const APP_STEPS: &[&str] = &[
        "app-gen",
        "app-npm",
        "app-check",
        "app-test",
        "app-build",
        "app-clippy",
        "app-cargo-test",
        "app-deny",
        "app-audit",
        "app-smoke",
    ];

    #[test]
    fn ci_app_steps_skip_without_node() {
        let root = crate::util::workspace_root();
        let s = steps(&root, &CiArgs::default(), &everything());
        let names: Vec<&str> = names(&s);
        assert_eq!(&names[names.len() - APP_STEPS.len()..], APP_STEPS);
        assert!(
            s.iter().all(|x| x.skip.is_none()),
            "with Node and the tools, every app step runs"
        );
        let shown = |s: &[Step], n: &str| s.iter().find(|x| x.name == n).unwrap().shown.clone();
        assert!(shown(&s, "app-clippy").contains("--manifest-path crates/caster-app/Cargo.toml"));
        assert!(shown(&s, "app-clippy").ends_with("--all-targets -- -D warnings"));
        // cargo-deny takes --config before `check`, never after it.
        assert_eq!(
            shown(&s, "app-deny"),
            "cargo deny --manifest-path crates/caster-app/Cargo.toml --config crates/caster-app/deny.toml --locked check"
        );
        assert_eq!(shown(&s, "app-audit"), "cargo audit -f crates/caster-app/Cargo.lock");

        let no_node = Tools {
            node: None,
            ..everything()
        };
        let s = steps(&root, &CiArgs::default(), &no_node);
        let skipped: Vec<(&str, &str)> = s
            .iter()
            .filter_map(|x| x.skip.as_deref().map(|why| (x.name.as_str(), why)))
            .collect();
        assert_eq!(
            skipped,
            [
                ("app-npm", "node not installed"),
                ("app-check", "node not installed"),
                ("app-test", "node not installed"),
                ("app-build", "node not installed"),
                ("app-clippy", "node not installed"),
                ("app-cargo-test", "node not installed"),
                ("app-smoke", "node not installed"),
            ],
            "only the Node steps skip: app-gen needs no Node, deny and audit read the lock"
        );
        // A skipped step does not fail the run: the summary shows the reason.
        let smoke = s.iter().find(|x| x.name == "app-smoke").unwrap();
        let table = summary(&[(smoke, &Outcome::Skipped("node not installed".into()), None)]);
        assert!(table.contains("skipped: node not installed"), "{table}");
    }

    #[test]
    fn ci_runs_every_step_in_order() {
        let root = crate::util::workspace_root();
        let s = steps(&root, &CiArgs::default(), &everything());
        assert_eq!(
            names(&s)[s.len() - APP_STEPS.len()..],
            *APP_STEPS,
            "the app's steps come last"
        );
        assert_eq!(
            names(&s)[..s.len() - APP_STEPS.len()],
            [
                "fmt",
                "clippy",
                "build",
                "test",
                "doctest",
                "check",
                "guard-scan",
                "reference",
                "screenshots",
                "quickstart",
                "msrv-build",
                "msrv-test",
                "book",
                "links",
                "plugin-validate",
                "deny",
                "audit",
                "machete",
            ]
        );
        assert!(s.iter().all(|x| x.skip.is_none()));
        let nightly = steps(
            &root,
            &CiArgs {
                nightly: true,
                ..CiArgs::default()
            },
            &everything(),
        );
        assert_eq!(
            names(&nightly)[s.len()..],
            [
                "mutants-caster-policy",
                "mutants-caster-formats",
                "mutants-caster-state",
                "hook-latency"
            ]
        );
        assert!(nightly[s.len()].shown.contains("score 90 % or more"));
    }

    #[test]
    fn ci_skips_only_the_steps_whose_tool_is_missing() {
        let root = crate::util::workspace_root();
        let none = Tools {
            rust_version: "1.95".into(),
            ..Tools::default()
        };
        let args = CiArgs {
            nightly: true,
            ..CiArgs::default()
        };
        let s = steps(&root, &args, &none);
        let skipped: Vec<(&str, &str)> = s
            .iter()
            .filter_map(|x| x.skip.as_deref().map(|why| (x.name.as_str(), why)))
            .collect();
        assert_eq!(
            skipped,
            [
                ("screenshots", "sh (Git Bash on Windows) not installed"),
                ("quickstart", "sh (Git Bash on Windows) not installed"),
                ("msrv-build", "the Rust 1.95 toolchain not installed"),
                ("msrv-test", "the Rust 1.95 toolchain not installed"),
                ("book", "mdbook not installed"),
                ("links", "lychee not installed"),
                ("plugin-validate", "the Claude Code CLI (claude) not installed"),
                ("deny", "cargo-deny not installed"),
                ("audit", "cargo-audit not installed"),
                ("machete", "cargo-machete not installed"),
                ("app-npm", "node not installed"),
                ("app-check", "node not installed"),
                ("app-test", "node not installed"),
                ("app-build", "node not installed"),
                ("app-clippy", "node not installed"),
                ("app-cargo-test", "node not installed"),
                ("app-deny", "cargo-deny not installed"),
                ("app-audit", "cargo-audit not installed"),
                ("app-smoke", "node not installed"),
                ("mutants-caster-policy", "cargo-mutants not installed"),
                ("mutants-caster-formats", "cargo-mutants not installed"),
                ("mutants-caster-state", "cargo-mutants not installed"),
            ]
        );
        // The required steps never skip: a missing cargo or rustc fails them instead.
        for name in [
            "fmt",
            "clippy",
            "build",
            "test",
            "check",
            "guard-scan",
            "reference",
            "hook-latency",
        ] {
            assert!(s.iter().any(|x| x.name == name && x.skip.is_none()), "{name}");
        }
    }

    #[test]
    fn ci_only_runs_the_named_steps_in_order_and_refuses_an_unknown_one() {
        let root = crate::util::workspace_root();
        let nightly = CiArgs {
            nightly: true,
            ..CiArgs::default()
        };
        let all = steps(&root, &nightly, &everything()).len();
        assert_eq!(select(steps(&root, &nightly, &everything()), &[]).unwrap().len(), all);
        let only = ["hook-latency".to_string(), "fmt".to_string()];
        let s = select(steps(&root, &nightly, &everything()), &only).unwrap();
        assert_eq!(names(&s), ["fmt", "hook-latency"]);
        let e = select(steps(&root, &CiArgs::default(), &everything()), &only[..1])
            .err()
            .unwrap();
        assert!(e.to_string().contains("no step named hook-latency"), "{e}");
        assert!(select(steps(&root, &nightly, &everything()), &["fmtt".to_string()]).is_err());
    }

    /// The commands of scripts/gate.sh: the quoted argument of each `step '<command>'` or `step "<command>"` line.
    fn gate_commands(gate: &str) -> Vec<&str> {
        gate.lines()
            .filter_map(|l| l.trim().strip_prefix("step "))
            .filter_map(|l| {
                let quote = l.chars().next().filter(|c| *c == '\'' || *c == '"')?;
                l[1..].split(quote).next()
            })
            .collect()
    }

    #[test]
    fn the_gate_command_names_no_removed_crate() {
        let root = crate::util::workspace_root();
        let gate = std::fs::read_to_string(root.join("scripts/gate.sh")).unwrap();
        let verify = gate_commands(&gate);
        assert!(verify.iter().all(|cmd| !cmd.contains("caster-exec")), "{verify:?}");
        // Every crate the gate names, in a step or in its path table, is a crate under crates/.
        let named: BTreeSet<&str> = gate
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .filter(|w| w.starts_with("caster-"))
            .collect();
        assert!(
            named.contains("caster-claude") && named.contains("caster-templates"),
            "{named:?}"
        );
        for name in &named {
            assert!(root.join("crates").join(name).join("Cargo.toml").is_file(), "{name}");
        }
        // The full gate: xtask ci's fmt and clippy, every workspace test with the canary features, xtask check.
        let s = steps(&root, &CiArgs::default(), &everything());
        let shown = |name: &str| s.iter().find(|x| x.name == name).unwrap().shown.clone();
        assert!(verify.contains(&shown("fmt").as_str()), "{verify:?}");
        assert!(verify.contains(&shown("clippy").as_str()), "{verify:?}");
        let gate_test = verify.iter().find(|v| v.starts_with("cargo test --workspace")).unwrap();
        assert!(
            gate_test.contains(&format!("--features {CANARY_FEATURES}")),
            "{gate_test}"
        );
        assert!(shown("test").contains(CANARY_FEATURES) && shown("doctest").contains(CANARY_FEATURES));
        assert!(
            verify.iter().any(|v| v.ends_with("-p xtask --locked -- check")),
            "{verify:?}"
        );
        // The commit gate: the packages' clippy, the workspace binaries, the packages' tests with CI=true, and the
        // canary features when caster-claude is one of them.
        for cmd in [
            "cargo clippy$flags --all-targets --locked -- -D warnings",
            "cargo build --workspace --bins --locked",
            "CI=true cargo test$flags --locked$features",
        ] {
            assert!(verify.contains(&cmd), "{cmd}: {verify:?}");
        }
        assert!(
            gate.contains(&format!("features=' --features {CANARY_FEATURES}'")),
            "the commit gate's canary features"
        );
    }

    #[test]
    fn the_gate_maps_staged_paths_to_the_packages_they_touch() {
        let root = crate::util::workspace_root();
        let sh = sh_program().expect("a POSIX sh (Git Bash on Windows) runs the gate");
        let map = |paths: &str| {
            let mut child = Command::new(&sh)
                .arg(root.join("scripts/gate.sh"))
                .arg("--map")
                .current_dir(&root)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            std::io::Write::write_all(&mut child.stdin.take().unwrap(), paths.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{paths}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        let cases = [
            // Docs only: the genericity check alone, as before; methodology/ counts as docs.
            ("README.md\ndocs/design/x.md\n", "fast"),
            ("methodology/rules.toml\n", "fast"),
            // Code: the packages each path names, sorted, docs adding none.
            ("crates/caster-core/src/lib.rs\ndocs/a.md\n", "commit caster-core"),
            (
                "xtask/src/ci.rs\nplugin/a\ntemplates/b\nmethodology/rules.toml\ncrates/caster-core/a.rs\ncrates/caster-core/b.rs\n",
                "commit caster-contracts caster-core caster-templates xtask",
            ),
            ("crates/caster-core/README.md\nfixtures/x.toml\n", "commit caster-core"),
            // Paths the table does not name, the crate outside the workspace, and an empty list: no package.
            ("fixtures/policy/x.toml\nschemas/v1/x.json\napp/src/a.ts\n", "commit"),
            ("crates/caster-app/src/main.rs\n", "commit"),
            ("", "commit"),
            // Workspace-wide inputs, and a dir under crates/ that is not a crate: the full gate.
            ("Cargo.lock\ncrates/caster-core/src/lib.rs\n", "full"),
            ("Cargo.toml\n", "full"),
            ("rust-toolchain.toml\n", "full"),
            (".cargo/config.toml\n", "full"),
            ("clippy.toml\n", "full"),
            ("scripts/gate.sh\n", "full"),
            ("scripts/git-hooks/pre-push\n", "full"),
            ("crates/caster-removed/src/lib.rs\n", "full"),
        ];
        for (paths, want) in cases {
            assert_eq!(map(paths), want, "{paths:?}");
        }
        // The table maps crates/<dir>/ to the package <dir>: every workspace crate is named after its dir.
        for entry in std::fs::read_dir(root.join("crates")).unwrap() {
            let dir = entry.unwrap().path();
            let Ok(manifest) = std::fs::read_to_string(dir.join("Cargo.toml")) else {
                continue;
            };
            let name = dir.file_name().unwrap().to_string_lossy().into_owned();
            assert!(manifest.contains(&format!("\nname = \"{name}\"\n")), "{name}");
        }
    }

    #[test]
    fn ci_finds_the_msrv_toolchain_by_its_rustup_name() {
        let list = "stable-x86_64-pc-windows-msvc (default)\n1.99.1-x86_64-pc-windows-msvc (active)\n";
        assert_eq!(msrv_toolchain(list, "1.95"), None);
        let with = format!("{list}1.95-x86_64-pc-windows-msvc\n");
        assert_eq!(
            msrv_toolchain(&with, "1.95").as_deref(),
            Some("1.95-x86_64-pc-windows-msvc")
        );
        let patch = "1.95.1-aarch64-apple-darwin\n";
        assert_eq!(
            msrv_toolchain(patch, "1.95").as_deref(),
            Some("1.95.1-aarch64-apple-darwin")
        );
        assert_eq!(msrv_toolchain("1.951-x86_64-unknown-linux-gnu\n", "1.95"), None);
        assert_eq!(msrv_toolchain("1.9-x86_64-unknown-linux-gnu\n", "1.95"), None);
        assert_eq!(msrv_toolchain(&with, ""), None);
        assert_eq!(
            workspace_rust_version(&crate::util::workspace_root()).unwrap(),
            env!("CARGO_PKG_RUST_VERSION")
        );
    }

    #[test]
    fn ci_moves_itself_aside_only_from_the_target_dir_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let debug = target.join("debug");
        let aside_dir = target.join(RELOCATED_DIR);
        std::fs::create_dir_all(&debug).unwrap();
        std::fs::create_dir_all(&aside_dir).unwrap();
        let exe = debug.join("xtask.exe");
        assert_eq!(
            aside_path(&exe, &target, true, 42),
            Some(aside_dir.join("xtask-42.exe"))
        );
        assert_eq!(aside_path(&exe, &target, false, 42), None);
        assert_eq!(aside_path(&aside_dir.join("xtask-7.exe"), &target, true, 42), None);
        assert_eq!(
            aside_path(&dir.path().join("bin").join("xtask.exe"), &target, true, 42),
            None
        );

        // The move itself: the file leaves the target's debug dir, and what an earlier run left is removed.
        std::fs::write(&exe, b"xtask").unwrap();
        std::fs::write(aside_dir.join("xtask-7.exe"), b"old").unwrap();
        let aside = aside_path(&exe, &target, true, 42).unwrap();
        move_aside(&exe, &aside);
        assert!(!exe.exists());
        assert_eq!(std::fs::read(&aside).unwrap(), b"xtask");
        assert!(!aside_dir.join("xtask-7.exe").exists());
    }

    #[test]
    fn ci_scores_mutants_and_reads_the_latency_rounds() {
        let json = serde_json::json!({"outcomes": [
            {"summary": "Success"},
            {"summary": "CaughtMutant"}, {"summary": "CaughtMutant"}, {"summary": "CaughtMutant"},
            {"summary": "MissedMutant"}, {"summary": "Unviable"}, {"summary": "Timeout"}
        ]});
        assert_eq!(mutants_score(&json), (3, 1, 75));
        assert_eq!(mutants_score(&serde_json::json!({"outcomes": []})), (0, 0, 100));
        let out = "caster hook pre-tool-use, round 1 of 200 spawns: p50 30 ms, p95 61 ms, max 90 ms; budget\n\
                   caster hook pre-tool-use, round 2 of 200 spawns: p50 28 ms, p95 44 ms, max 70 ms; budget\n";
        assert_eq!(latency_p95s(out), [61, 44]);
        assert_eq!(
            trend_line("2026-11-15T10:00Z", "35f8113a", &[61, 44]),
            "2026-11-15T10:00Z\t35f8113a\t44\n"
        );
        assert_eq!(trend_line("t", "c", &[]), "t\tc\tunknown\n");
    }

    #[test]
    fn ci_summary_names_each_result() {
        let root = crate::util::workspace_root();
        let none = Tools {
            rust_version: "1.95".into(),
            ..Tools::default()
        };
        let s = steps(&root, &CiArgs::default(), &none);
        let book = s.iter().find(|x| x.name == "book").unwrap();
        let fmt = &s[0];
        let clippy = &s[1];
        let build = &s[3];
        let passed = Outcome::Passed;
        let failed = Outcome::Failed("exit code: 1".into());
        let skipped = Outcome::Skipped(book.skip.clone().unwrap());
        let rows = [
            (fmt, &passed, Some(Duration::from_secs(3))),
            (clippy, &failed, Some(Duration::from_secs(75))),
            (build, &Outcome::NotRun, None),
            (book, &skipped, None),
        ];
        let table = summary(&rows);
        let lines: Vec<&str> = table.lines().collect();
        assert!(lines[0].contains("step") && lines[0].contains("result"), "{table}");
        assert!(lines[1].contains("ok") && lines[1].contains("3s") && lines[1].ends_with("cargo fmt --all -- --check"));
        assert!(lines[2].contains("FAILED") && lines[2].contains("1m 15s") && lines[2].ends_with("(exit code: 1)"));
        assert!(lines[3].contains("not run"), "{table}");
        assert!(lines[4].ends_with("skipped: mdbook not installed"), "{table}");
    }
}
