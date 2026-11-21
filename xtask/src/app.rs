//! `xtask app`: the desktop app's build steps (docs/design/app.md §5.4, §5.5).
//!
//! | Subcommand | Does |
//! |---|---|
//! | `app build [--release]` | `npm ci` when the lock changed, `npm run build`, the app's cargo build with `custom-protocol`, `--write-ipc`, `app gen`, `npm run check` |
//! | `app gen [--check]` | the TypeScript generator of §3.7 (`xtask/src/tsgen.rs`); `--check` writes nothing and fails on drift (APP001) |
//! | `app run` | builds when the app is missing, then starts the debug app |
//! | `app check` | `app gen --check`, `npm run check`, `npm test`, the app's `cargo fmt --check`, `cargo clippy` and `cargo test`, the app capability rules (CAP011), `cargo deny` with the app's config when installed |
//! | `app gate` | for the commit gate: nothing unless a staged path is under `app/` or `crates/caster-app/`, then `app check` without the deny step; without Node it says why it skipped and passes |
//! | `app smoke` | builds the release app (`custom-protocol`) and the demo project under `build/app/demo/`, runs `caster-app --smoke` on it and fails on a bad report (§6.4); needs an interactive desktop |
//! | `app dev` | Vite's dev server on 127.0.0.1:5173 and the debug app pointed at it, the only build without `custom-protocol` |
//!
//! Every subcommand that needs Node fails without it, exit 2, with the message of §5.5; `app gen` needs no Node.
//! The app is its own cargo workspace and builds into its own target dir ([`app_target_dir`]), so it never
//! invalidates the main workspace's fingerprints. `xtask dist` and `xtask install --app` reuse [`compile`] (the
//! frontend and the release exe, nothing written to the tree) and `xtask dist` the installer helpers
//! ([`tauri_cli`], [`build_installer`]); the size-optimised release profile lives in `crates/caster-app/Cargo.toml`.

use crate::util::{EXIT_ERROR, Finding, cargo, fail, read_optional, report, root_or_default, write_if_changed};
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The message of §5.5 when Node is missing.
pub const NO_NODE: &str = "Node.js not found: the desktop app needs Node LTS at build time (C:\\Program Files\\nodejs). \
                           Install it (docs/design/app.md §5.1), then run `cargo xtask app build`.";

/// The app crate's manifest, relative to the repository root.
pub const APP_MANIFEST: &str = "crates/caster-app/Cargo.toml";

#[derive(Debug, Clone, clap::Args)]
pub struct AppArgs {
    #[command(subcommand)]
    pub cmd: AppCmd,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR", global = true)]
    pub root: Option<PathBuf>,
}

#[derive(Debug, Clone, clap::Subcommand)]
pub enum AppCmd {
    /// Build the frontend and the app (with `custom-protocol`), write ipc.json, generate the TypeScript, type-check.
    Build {
        /// A release build with the app's own release profile.
        #[arg(long)]
        release: bool,
    },
    /// Generate app/src/lib/gen/ from ipc.json and the contract schemas (needs no Node).
    Gen {
        /// Write nothing; fail on drift (APP001).
        #[arg(long)]
        check: bool,
    },
    /// Build when needed, then start the debug app.
    Run,
    /// Every check of the app: generated types, TypeScript and ESLint, vitest, fmt, clippy, tests, capability rules, deny.
    Check,
    /// For the commit gate: `app check` without deny, only when an app path is staged; skips without Node.
    Gate,
    /// The release app's `--smoke` self-test on the demo project under build/app/demo/ (interactive desktop).
    Smoke {
        /// Measure the open and closed-to-tray process trees into build/app/budget.tsv.
        #[arg(long)]
        measure: bool,
    },
    /// Vite's dev server and the debug app pointed at it (the only build without `custom-protocol`).
    Dev,
}

pub fn run(args: &AppArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    match &args.cmd {
        AppCmd::Gen { check } => gen_step(&root, *check),
        AppCmd::Build { release } => with_node(|node| build(&root, node, *release).map(|_| ())),
        AppCmd::Run => with_node(|node| run_app(&root, node)),
        AppCmd::Check => with_node(|node| check(&root, node, true)),
        AppCmd::Gate => gate(&root),
        AppCmd::Smoke { measure } => with_node(|node| smoke(&root, node, *measure)),
        AppCmd::Dev => with_node(|node| dev(&root, node)),
    }
}

/// Node, found on PATH or in its default install dir.
pub fn node() -> Option<Node> {
    find_node(std::env::var_os("PATH").as_deref(), &default_node_dirs())
}

/// Runs `f` with Node found, or fails with the message of §5.5.
fn with_node(f: impl FnOnce(&Node) -> Result<()>) -> ExitCode {
    let Some(node) = node() else {
        eprintln!("{NO_NODE}");
        return ExitCode::from(EXIT_ERROR);
    };
    match f(&node) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail("app", &e),
    }
}

/// Where Node is when it is not on PATH: the installer's default on Windows.
pub fn default_node_dirs() -> Vec<PathBuf> {
    if cfg!(windows) {
        vec![PathBuf::from(r"C:\Program Files\nodejs")]
    } else {
        Vec::new()
    }
}

/// Node and npm, side by side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub node: PathBuf,
    pub npm: PathBuf,
}

/// Node in a `PATH` dir, else in one of `fallback`; npm is the one beside it (`npm.cmd` on Windows, which xtask
/// calls directly, so PowerShell's execution policy does not matter).
pub fn find_node(path: Option<&OsStr>, fallback: &[PathBuf]) -> Option<Node> {
    let (node_file, npm_file) = if cfg!(windows) {
        ("node.exe", "npm.cmd")
    } else {
        ("node", "npm")
    };
    path.into_iter()
        .flat_map(std::env::split_paths)
        .chain(fallback.iter().cloned())
        .find(|d| d.join(node_file).is_file() && d.join(npm_file).is_file())
        .map(|d| Node {
            node: d.join(node_file),
            npm: d.join(npm_file),
        })
}

/// The app's target dir: `<CARGO_TARGET_DIR>-app` when the workspace builds into a target dir of its own (a slice's
/// `build/<SLICE>/target` gives `build/<SLICE>/target-app`), else `target/app`.
pub fn app_target_dir(root: &Path) -> PathBuf {
    app_target_from(root, std::env::var_os("CARGO_TARGET_DIR").as_deref())
}

fn app_target_from(root: &Path, cargo_target: Option<&OsStr>) -> PathBuf {
    match cargo_target.filter(|t| !t.is_empty()) {
        Some(t) => {
            let t = PathBuf::from(t);
            let t = if t.is_absolute() { t } else { root.join(t) };
            let mut s = t.into_os_string();
            s.push("-app");
            PathBuf::from(s)
        }
        None => root.join("target").join("app"),
    }
}

/// The built app: `<target>/<profile>/caster-app[.exe]`.
pub fn app_exe(root: &Path, release: bool) -> PathBuf {
    app_target_dir(root)
        .join(if release { "release" } else { "debug" })
        .join(format!("caster-app{}", std::env::consts::EXE_SUFFIX))
}

/// `>=22.12` against `v26.1.0`: whether the version meets the floor. An unreadable floor accepts.
pub fn node_meets(version: &str, engines: &str) -> bool {
    let parse = |s: &str| -> Option<(u64, u64)> {
        let mut it = s.trim().trim_start_matches(['v', '>', '=', ' ']).split('.');
        Some((
            it.next()?.trim().parse().ok()?,
            it.next().unwrap_or("0").trim().parse().ok()?,
        ))
    };
    match (parse(version), parse(engines)) {
        (Some(v), Some(floor)) => v >= floor,
        (None, Some(_)) => false,
        _ => true,
    }
}

fn status(cmd: &mut Command, what: &str) -> Result<()> {
    eprintln!("app: {what}");
    let st = cmd.status().with_context(|| format!("cannot run {what}"))?;
    if !st.success() {
        bail!("{what} failed ({st})");
    }
    Ok(())
}

/// Checks Node against `engines.node` of app/package.json.
fn check_node_version(root: &Path, node: &Node) -> Result<()> {
    let pkg: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("app/package.json")).context("cannot read app/package.json")?,
    )
    .context("cannot parse app/package.json")?;
    let floor = pkg
        .pointer("/engines/node")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let out = Command::new(&node.node)
        .arg("--version")
        .output()
        .context("cannot run node --version")?;
    let version = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !node_meets(&version, floor) {
        bail!("Node {version} is older than engines.node {floor} (docs/design/app.md §5.1)");
    }
    Ok(())
}

/// `npm ci` when `package-lock.json` changed since the last install (a stamp in `node_modules/`).
fn npm_ci_if_needed(root: &Path, node: &Node) -> Result<()> {
    let app = root.join("app");
    let lock = std::fs::read(app.join("package-lock.json")).context("cannot read app/package-lock.json")?;
    let sha = hex::encode(Sha256::digest(&lock));
    let stamp = app.join("node_modules/.caster-lock-sha");
    if read_optional(&stamp)?.as_deref().map(str::trim) == Some(sha.as_str()) {
        return Ok(());
    }
    status(Command::new(&node.npm).arg("ci").current_dir(&app), "npm ci")?;
    std::fs::write(&stamp, format!("{sha}\n")).context("cannot write the npm stamp")?;
    Ok(())
}

/// The frontend and the exe, nothing else: `npm ci` when the lock changed, `npm run build`, and the app's cargo
/// build with `custom-protocol`. It writes no tracked file, so `xtask dist` and `xtask install --app` use it; `app
/// build` adds the IPC manifest, the generated TypeScript and the type check. Returns the built exe.
pub fn compile(root: &Path, node: &Node, release: bool) -> Result<PathBuf> {
    check_node_version(root, node)?;
    npm_ci_if_needed(root, node)?;
    let app = root.join("app");
    status(
        Command::new(&node.npm).args(["run", "build"]).current_dir(&app),
        "npm run build",
    )?;
    let target = app_target_dir(root);
    let mut cmd = cargo();
    cmd.current_dir(root).args([
        "build",
        "--manifest-path",
        APP_MANIFEST,
        "--target-dir",
        &target.to_string_lossy(),
        "--locked",
        "--features",
        "custom-protocol",
    ]);
    if release {
        cmd.arg("--release");
    }
    status(&mut cmd, "cargo build of the app (custom-protocol)")?;
    Ok(app_exe(root, release))
}

/// The whole build of §5.4; returns the built exe.
pub fn build(root: &Path, node: &Node, release: bool) -> Result<PathBuf> {
    let exe = compile(root, node, release)?;
    let app = root.join("app");
    let ipc_data = app_target_dir(root).join("ipc-data");
    status(
        Command::new(&exe)
            .current_dir(root)
            .arg("--write-ipc")
            .arg(root.join(crate::tsgen::MANIFEST))
            .arg("--data-dir")
            .arg(&ipc_data),
        "caster-app --write-ipc",
    )?;
    let written = write_generated(root)?;
    eprintln!("app: generated TypeScript: {written}");
    status(
        Command::new(&node.npm).args(["run", "check"]).current_dir(&app),
        "npm run check",
    )?;
    eprintln!("app: built {}", exe.display());
    Ok(exe)
}

/// Writes the generated files; returns which changed.
fn write_generated(root: &Path) -> Result<String> {
    let g = crate::tsgen::generate(root)?;
    let mut changed = Vec::new();
    for (rel, text) in [
        (crate::tsgen::CONTRACTS_TS, &g.contracts),
        (crate::tsgen::IPC_TS, &g.ipc),
    ] {
        if write_if_changed(&root.join(rel), text)? {
            changed.push(rel);
        }
    }
    Ok(if changed.is_empty() {
        "unchanged".into()
    } else {
        changed.join(", ")
    })
}

/// `app gen [--check]`.
fn gen_step(root: &Path, check: bool) -> ExitCode {
    if !check {
        return match write_generated(root) {
            Ok(s) => {
                println!("app gen: {s}");
                ExitCode::SUCCESS
            }
            Err(e) => fail("app gen", &e),
        };
    }
    match drift(root) {
        Ok(findings) => report("app gen", findings, "app/src/lib/gen/ is current"),
        Err(e) => fail("app gen", &e),
    }
}

/// APP001 for every generated file that differs from a fresh generation.
pub fn drift(root: &Path) -> Result<Vec<Finding>> {
    let g = crate::tsgen::generate(root)?;
    let mut f = Vec::new();
    for (rel, text) in [
        (crate::tsgen::CONTRACTS_TS, &g.contracts),
        (crate::tsgen::IPC_TS, &g.ipc),
    ] {
        if read_optional(&root.join(rel))?.as_deref() != Some(text.as_str()) {
            f.push(Finding::file(
                rel,
                "APP001",
                "stale or missing generated TypeScript; run `cargo xtask app build` (or `app gen`)",
            ));
        }
    }
    Ok(f)
}

/// `app run`: builds when the debug app is missing, then starts it on this repository and waits for it.
fn run_app(root: &Path, node: &Node) -> Result<()> {
    let exe = app_exe(root, false);
    let exe = if exe.is_file() { exe } else { build(root, node, false)? };
    status(Command::new(&exe).arg("-C").arg(root), "caster-app")
}

// ───────────────────────────── check and gate

/// The paths whose staged change makes `app gate` run the app's checks.
pub const APP_PATHS: &[&str] = &["app/", "crates/caster-app/"];
/// The app's cargo-deny config (docs/design/app.md §5.8).
pub const APP_DENY: &str = "crates/caster-app/deny.toml";
/// `cargo deny` of the app. `--config` and `--manifest-path` are options of cargo-deny itself, before `check`
/// (cargo-deny 0.20 refuses them after it).
pub const APP_DENY_ARGS: &[&str] = &[
    "deny",
    "--manifest-path",
    APP_MANIFEST,
    "--config",
    APP_DENY,
    "--locked",
    "check",
];
/// The app's lock file.
pub const APP_LOCK: &str = "crates/caster-app/Cargo.lock";

/// Whether a staged path is one of the app's.
pub fn touches_app(staged: &[String]) -> bool {
    staged
        .iter()
        .any(|p| APP_PATHS.iter().any(|a| p.replace('\\', "/").starts_with(a)))
}

/// A cargo command on the app's own workspace and target dir: `cargo <sub> --manifest-path … --target-dir …
/// --locked <rest>`.
pub fn app_cargo_args(root: &Path, sub: &str, rest: &[&str]) -> Vec<String> {
    let mut v = vec![
        sub.to_string(),
        "--manifest-path".into(),
        APP_MANIFEST.into(),
        "--target-dir".into(),
        app_target_dir(root).display().to_string(),
        "--locked".into(),
    ];
    v.extend(rest.iter().map(|s| (*s).to_string()));
    v
}

/// Whether a cargo subcommand (`cargo-deny`) is installed, without running it.
fn cargo_tool(root: &Path, name: &str) -> bool {
    crate::ci::Tools::probe(root).found.contains(name)
}

/// `app check` (§5.4); `deny` adds the cargo-deny step when cargo-deny is installed.
pub fn check(root: &Path, node: &Node, deny: bool) -> Result<()> {
    let drift = drift(root)?;
    if !drift.is_empty() {
        bail!("app/src/lib/gen/ is stale (APP001); run `cargo xtask app build`");
    }
    check_node_version(root, node)?;
    npm_ci_if_needed(root, node)?;
    let app = root.join("app");
    status(
        Command::new(&node.npm).args(["run", "check"]).current_dir(&app),
        "npm run check",
    )?;
    status(Command::new(&node.npm).arg("test").current_dir(&app), "npm test")?;
    // build.rs needs app/dist; a fresh clone has none.
    if !app.join("dist/index.html").is_file() {
        status(
            Command::new(&node.npm).args(["run", "build"]).current_dir(&app),
            "npm run build",
        )?;
    }
    status(
        cargo()
            .current_dir(root)
            .args(["fmt", "--manifest-path", APP_MANIFEST, "--", "--check"]),
        "cargo fmt --check of the app",
    )?;
    status(
        cargo().current_dir(root).args(app_cargo_args(
            root,
            "clippy",
            &["--all-targets", "--", "-D", "warnings"],
        )),
        "cargo clippy of the app",
    )?;
    status(
        cargo()
            .current_dir(root)
            .env("CI", "true")
            .args(app_cargo_args(root, "test", &[])),
        "cargo test of the app",
    )?;
    let rules = crate::capabilities::app_findings(root, &crate::workspace::members(root)?)?;
    if !rules.is_empty() {
        for f in &rules {
            eprintln!("{}:{}: {}: {}", f.path, f.line, f.rule, f.message);
        }
        bail!("the app capability rules failed (CAP011)");
    }
    let read = |rel: &str| std::fs::read_to_string(root.join(rel)).with_context(|| format!("cannot read {rel}"));
    let moved = pin_differences(&read("Cargo.lock")?, &read(APP_LOCK)?)?;
    if !moved.is_empty() {
        bail!("{APP_LOCK} moved pins of the root lock: {}", moved.join("; "));
    }
    if deny {
        if cargo_tool(root, "cargo-deny") {
            status(cargo().current_dir(root).args(APP_DENY_ARGS), "cargo deny of the app")?;
        } else {
            eprintln!("app: cargo deny skipped: cargo-deny not installed");
        }
    }
    // The shipped JavaScript dependencies, for information (§5.8).
    let _ = Command::new(&node.npm)
        .args(["ls", "--omit=dev", "--all"])
        .current_dir(&app)
        .status();
    eprintln!("app check: ok");
    Ok(())
}

/// The paths staged in `root`'s index.
fn staged(root: &Path) -> Result<Vec<String>> {
    let out = Command::new("git")
        .current_dir(root)
        .args(["diff", "--cached", "--name-only", "-z"])
        .output()
        .context("cannot run git diff --cached")?;
    if !out.status.success() {
        bail!("git diff --cached failed");
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect())
}

/// `app gate` (§5.6): returns at once when no app path is staged; without Node it prints why it skipped and passes.
fn gate(root: &Path) -> ExitCode {
    let paths = match staged(root) {
        Ok(p) => p,
        Err(e) => return fail("app gate", &e),
    };
    if !touches_app(&paths) {
        println!("app gate: no staged path under app/ or crates/caster-app/; nothing to check");
        return ExitCode::SUCCESS;
    }
    let Some(node) = node() else {
        println!("app gate: skipped: node not installed (the slice acceptance and `cargo xtask ci` check the app)");
        return ExitCode::SUCCESS;
    };
    match check(root, &node, false) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail("app gate", &e),
    }
}

// ───────────────────────────── smoke

/// The demo project and every file of a smoke run, relative to the root.
pub const DEMO_DIR: &str = "build/app/demo";
/// The script that builds the README demo project, which the smoke runs the app on.
pub const DEMO_SCRIPT: &str = "scripts/screenshots-demo.sh";
/// The page origin of the embedded app on Windows (`custom-protocol`, §3.1).
pub const APP_ORIGIN: &str = "http://tauri.localhost";
/// The longest wait for the smoke run; the app gives up on its own after 60 s.
const SMOKE_WAIT: std::time::Duration = std::time::Duration::from_secs(120);
/// The variables a smoke run keeps from this environment: the system's own (§6.4).
const SYSTEM_VARS: &[&str] = &[
    "SystemRoot",
    "windir",
    "SystemDrive",
    "ComSpec",
    "PATHEXT",
    "OS",
    "PROCESSOR_ARCHITECTURE",
    "PROCESSOR_IDENTIFIER",
    "NUMBER_OF_PROCESSORS",
    "COMPUTERNAME",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "CommonProgramFiles",
    "CommonProgramFiles(x86)",
    "PUBLIC",
];

/// Where a smoke run could write outside the demo dir if the isolation failed: the app's default data dir, Tauri's
/// identifier dirs and WebView2's default profile beside the exe. The smoke compares them before and after.
fn escape_dirs(exe: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for var in ["LOCALAPPDATA", "APPDATA"] {
        if let Some(base) = std::env::var_os(var).filter(|b| !b.is_empty()) {
            let base = PathBuf::from(base);
            v.push(base.join("local.caster.desktop"));
            v.push(base.join("caster").join("app"));
        }
    }
    if let Some(dir) = exe.parent() {
        v.push(dir.join(format!("caster-app{}.WebView2", std::env::consts::EXE_SUFFIX)));
        v.push(dir.join("EBWebView"));
    }
    v
}

/// Every file under `dirs` with its size and modification time.
fn file_states(dirs: &[PathBuf]) -> std::collections::BTreeMap<PathBuf, (u64, Option<std::time::SystemTime>)> {
    let mut m = std::collections::BTreeMap::new();
    for d in dirs.iter().filter(|d| d.exists()) {
        for e in walkdir::WalkDir::new(d).into_iter().flatten() {
            if let Ok(meta) = e.metadata()
                && meta.is_file()
            {
                m.insert(e.path().to_path_buf(), (meta.len(), meta.modified().ok()));
            }
        }
    }
    m
}

fn under(path: &str, dir: &Path) -> bool {
    let norm = |s: &str| s.replace('\\', "/").trim_end_matches('/').to_lowercase();
    let p = norm(path);
    let d = norm(&dir.to_string_lossy());
    let p = p.strip_prefix("//?/").unwrap_or(&p);
    let d = d.strip_prefix("//?/").unwrap_or(&d);
    p == d || p.starts_with(&format!("{d}/"))
}

/// Lists the demo's `acme-api` in the demo's user config (`home/caster-user.toml`), with any `extra` entries
/// (`(id, folder)`): the app opens only a listed project (docs/design/app.md §11.6). The demo script runs no
/// `caster setup`, so the entry is written here, in the demo's own config, never the owner's.
pub fn list_demo_projects(demo: &Path, extra: &[(&str, &Path)]) -> Result<()> {
    let file = demo.join("home").join("caster-user.toml");
    let mut text = std::fs::read_to_string(&file).with_context(|| format!("cannot read {}", file.display()))?;
    let fwd = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let acme = demo.join("acme-api");
    for (id, folder) in std::iter::once(("acme-api", acme.as_path())).chain(extra.iter().copied()) {
        if !text.contains(&format!("[projects.{id}]")) {
            text.push_str(&format!("\n[projects.{id}]\nrepo = '{}'\n", fwd(folder)));
        }
    }
    std::fs::write(&file, text).with_context(|| format!("cannot write {}", file.display()))
}

/// What is wrong with a smoke run (§6.4): its exit, its origin, CSP violations, page errors, the Project screen and
/// its overview, and every written file outside `demo` (from the report and from `escaped`). Empty when it passed.
pub fn smoke_problems(report: &serde_json::Value, demo: &Path, exit_ok: bool, escaped: &[String]) -> Vec<String> {
    let mut v = Vec::new();
    if !exit_ok {
        v.push("the app exited with a failure".to_string());
    }
    let origin = report["origin"].as_str().unwrap_or_default();
    if origin != APP_ORIGIN {
        v.push(format!(
            "the page origin is {origin:?}, not {APP_ORIGIN} (a build without custom-protocol loads 127.0.0.1:5173)"
        ));
    }
    let list = |k: &str| -> Vec<String> {
        report[k]
            .as_array()
            .map(|a| a.iter().map(|x| x.as_str().unwrap_or_default().to_string()).collect())
            .unwrap_or_default()
    };
    let csp = list("csp_violations");
    if !csp.is_empty() {
        v.push(format!("{} CSP violation(s): {}", csp.len(), csp.join("; ")));
    }
    let errors = list("errors");
    if !errors.is_empty() {
        v.push(format!("page errors: {}", errors.join("; ")));
    }
    let project = report["screens"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["name"] == "project"));
    match project {
        None => v.push("the report lists no Project screen (the demo project did not open)".to_string()),
        Some(s) if s["ok"] != true || s["cards"].as_u64().unwrap_or(0) != 1 => {
            v.push(format!(
                "the Project screen did not show the open project's overview: {s}"
            ));
        }
        Some(_) => {}
    }
    let outside: Vec<String> = list("written")
        .into_iter()
        .filter(|w| !under(w, demo))
        .chain(escaped.iter().cloned())
        .collect();
    if !outside.is_empty() {
        v.push(format!(
            "{} file(s) written outside {DEMO_DIR}/: {}",
            outside.len(),
            outside.join(", ")
        ));
    }
    v
}

pub const OPEN_MEMORY_BUDGET: u64 = 200_000_000;
pub const TRAY_MEMORY_BUDGET: u64 = 60_000_000;

/// The two process-tree private working sets, their working-set sums, and lifecycle evidence.
pub fn budget_tsv(report: &serde_json::Value) -> Result<String> {
    let number = |key| {
        report[key]
            .as_u64()
            .with_context(|| format!("the smoke report has no numeric {key}"))
    };
    let open = number("memory_open")?;
    let open_private = number("memory_open_private")?;
    let tray = number("memory_tray")?;
    let tray_private = number("memory_tray_private")?;
    let destroyed = report["webview_destroyed"].as_bool() == Some(true);
    let reopened = report["app_window_reopens_from_tray"].as_bool() == Some(true);
    if !destroyed || !reopened {
        bail!("tray measurement needs webview destruction and a reopened window");
    }
    Ok(format!(
        "state\tprivate_working_set_bytes\tbudget_bytes\tworking_set_bytes_shared_pages_once_per_process\twebview_destroyed\treopened\n\
         window_open\t{open_private}\t{OPEN_MEMORY_BUDGET}\t{open}\t\t\n\
         tray_after_10s\t{tray_private}\t{TRAY_MEMORY_BUDGET}\t{tray}\t{destroyed}\t{reopened}\n"
    ))
}

/// The per-process detail behind both process-tree memory samples.
pub fn budget_processes_tsv(report: &serde_json::Value) -> Result<String> {
    let mut text = String::from("state\tpid\tprocess\trole\tworking_set_bytes\tprivate_working_set_bytes\n");
    for (state, key) in [
        ("window_open", "memory_open_processes"),
        ("tray_after_10s", "memory_tray_processes"),
    ] {
        let processes = report[key]
            .as_array()
            .with_context(|| format!("the smoke report has no process list {key}"))?;
        for process in processes {
            let number = |field| {
                process[field]
                    .as_u64()
                    .with_context(|| format!("a {key} process has no numeric {field}"))
            };
            text.push_str(&format!(
                "{state}\t{}\t{}\t{}\t{}\t{}\n",
                number("pid")?,
                process["name"].as_str().unwrap_or_default(),
                process["role"].as_str().unwrap_or_default(),
                number("working_set_bytes")?,
                number("private_working_set_bytes")?,
            ));
        }
    }
    Ok(text)
}

/// `app smoke` (§6.4): the release app on the demo project, with an emptied environment and its own data dir.
fn smoke(root: &Path, node: &Node, measure: bool) -> Result<()> {
    let exe = build(root, node, true)?;
    status(
        cargo()
            .current_dir(root)
            .args(["build", "-p", "caster", "--bin", "caster", "--locked"]),
        "cargo build -p caster (the demo's CLI)",
    )?;
    let caster = crate::util::workspace_bin(root, "caster").context("the caster binary is not built")?;
    // Under the checkout, or in the temp dir when the checkout is a linked worktree (a lane).
    let demo = crate::util::demo_dir(root, root.join(DEMO_DIR), "app-demo");
    let bin = root.join("build/app/bin");
    if bin.exists() {
        std::fs::remove_dir_all(&bin).with_context(|| format!("cannot clear {}", bin.display()))?;
    }
    std::fs::create_dir_all(&bin).with_context(|| format!("cannot create {}", bin.display()))?;
    // A copy, so a later build may replace the original while the demo runs (Windows locks a running exe).
    let copied = bin.join(caster.file_name().context("a binary has a file name")?);
    std::fs::copy(&caster, &copied).with_context(|| format!("cannot copy {}", caster.display()))?;
    let sh = crate::util::sh_program().context("no POSIX sh (Git Bash on Windows) to build the demo project")?;
    let o = Command::new(&sh)
        .current_dir(root)
        .arg(DEMO_SCRIPT)
        .arg(&bin)
        .arg(&demo)
        .output()
        .context("cannot run the demo script")?;
    if !o.status.success() {
        bail!(
            "the demo script failed:\n{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
    }
    list_demo_projects(&demo, &[])?;
    let home = demo.join("home");
    let tmp = demo.join("tmp");
    let report_file = demo.join("smoke-report.json");
    std::fs::create_dir_all(&tmp).with_context(|| format!("cannot create {}", tmp.display()))?;
    let watched = escape_dirs(&exe);
    let before = file_states(&watched);

    let mut cmd = Command::new(&exe);
    cmd.current_dir(&demo).env_clear();
    for k in SYSTEM_VARS {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    let path = std::env::join_paths(
        std::iter::once(bin.clone()).chain(std::env::var_os("PATH").iter().flat_map(std::env::split_paths)),
    )
    .context("cannot build PATH")?;
    cmd.env("PATH", path)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("APPDATA", home.join("AppData/Roaming"))
        .env("LOCALAPPDATA", home.join("AppData/Local"))
        .env("TEMP", &tmp)
        .env("TMP", &tmp)
        .env("CASTER_CONFIG", home.join("caster-user.toml"))
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .arg("--smoke")
        .arg(&report_file)
        .arg("--data-dir")
        .arg(demo.join("app-data"))
        .arg("-C")
        .arg(demo.join("acme-api"));
    if measure {
        cmd.arg("--measure-tray");
    }
    eprintln!("app: caster-app --smoke on {}", demo.display());
    let started = std::time::Instant::now();
    let mut child = cmd.spawn().with_context(|| format!("cannot start {}", exe.display()))?;
    let exit_ok = loop {
        if let Some(st) = child.try_wait().context("cannot wait for the app")? {
            break st.success();
        }
        if started.elapsed() > SMOKE_WAIT {
            let _ = child.kill();
            bail!("the smoke run did not end within {} s", SMOKE_WAIT.as_secs());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let after = file_states(&watched);
    let escaped: Vec<String> = after
        .iter()
        .filter(|(p, s)| before.get(*p) != Some(*s))
        .map(|(p, _)| p.display().to_string())
        .collect();
    let text = std::fs::read_to_string(&report_file)
        .with_context(|| format!("the app wrote no report at {}", report_file.display()))?;
    let report: serde_json::Value = serde_json::from_str(&text).context("the smoke report is not JSON")?;
    for s in report["screens"].as_array().into_iter().flatten() {
        eprintln!(
            "app smoke: screen {} ok={} landmarks={} cards={} in {} ms",
            s["name"].as_str().unwrap_or_default(),
            s["ok"],
            s["landmarks"],
            s["cards"],
            s["ms"]
        );
    }
    let written = report["written"].as_array().map_or(0, Vec::len);
    eprintln!(
        "app smoke: origin {}, {} CSP violation(s), {} written path(s) reported, {} changed outside the demo, {:.1} s",
        report["origin"].as_str().unwrap_or_default(),
        report["csp_violations"].as_array().map_or(0, Vec::len),
        written,
        escaped.len(),
        started.elapsed().as_secs_f64()
    );
    let problems = smoke_problems(&report, &demo, exit_ok, &escaped);
    if !problems.is_empty() {
        bail!("the smoke failed: {}", problems.join("; "));
    }
    if measure {
        let budget = budget_tsv(&report)?;
        let budget_file = root.join("build/app/budget.tsv");
        std::fs::write(&budget_file, budget).with_context(|| format!("cannot write {}", budget_file.display()))?;
        let processes_file = root.join("build/app/budget-processes.tsv");
        std::fs::write(&processes_file, budget_processes_tsv(&report)?)
            .with_context(|| format!("cannot write {}", processes_file.display()))?;
        let open = report["memory_open"].as_u64().unwrap_or_default();
        let open_private = report["memory_open_private"].as_u64().unwrap_or_default();
        let tray = report["memory_tray"].as_u64().unwrap_or_default();
        let tray_private = report["memory_tray_private"].as_u64().unwrap_or_default();
        eprintln!(
            "app smoke: private memory open={open_private} B (working set {open} B), tray after 10 s={tray_private} B (working set {tray} B) ({})",
            budget_file.display()
        );
        if open_private > OPEN_MEMORY_BUDGET * 125 / 100 || tray_private > TRAY_MEMORY_BUDGET * 125 / 100 {
            bail!("the process-tree private working set is more than 25% over budget");
        }
    }
    eprintln!("app smoke: ok ({})", report_file.display());
    Ok(())
}

// ───────────────────────────── dev

/// `app dev`: Vite on 127.0.0.1:5173 and the debug app (no `custom-protocol`) pointed at it; Vite stops with the app.
fn dev(root: &Path, node: &Node) -> Result<()> {
    check_node_version(root, node)?;
    npm_ci_if_needed(root, node)?;
    let app = root.join("app");
    // Vite started through node itself, so stopping it stops the server rather than an npm wrapper.
    let mut vite = Command::new(&node.node)
        .args([
            "node_modules/vite/bin/vite.js",
            "--host",
            "127.0.0.1",
            "--port",
            "5173",
            "--strictPort",
        ])
        .current_dir(&app)
        .spawn()
        .context("cannot start Vite's dev server")?;
    let ran = (|| {
        status(
            cargo().current_dir(root).args(app_cargo_args(root, "build", &[])),
            "cargo build of the debug app (dev server, no custom-protocol)",
        )?;
        status(
            Command::new(app_exe(root, false))
                .arg("-C")
                .arg(root)
                .arg("--data-dir")
                .arg(root.join("build/app/dev-data")),
            "caster-app (dev)",
        )
    })();
    let _ = vite.kill();
    let _ = vite.wait();
    ran
}

// ───────────────────────────── the installer (`xtask dist`, §5.7)

/// The Tauri CLI 2's entry script, relative to the root: the `app/` devDependency `@tauri-apps/cli`, which `npm ci`
/// installs (§5.1). xtask runs it with Node; nothing is cargo-installed.
pub const TAURI_CLI: &str = "app/node_modules/@tauri-apps/cli/tauri.js";
/// What dist says when the Tauri CLI is missing.
pub const NO_TAURI_CLI: &str = "skipped: tauri-cli not installed";
/// The installer's file name starts with the `productName` of `tauri.conf.json`, then `_<version>_`; it ends with
/// `-setup.exe` (`caster_0.1.0_x64-setup.exe`).
pub const INSTALLER_PRODUCT: &str = "caster";

/// The Tauri CLI, when `npm ci` installed it.
pub fn tauri_cli(root: &Path) -> Option<PathBuf> {
    Some(root.join(TAURI_CLI)).filter(|p| p.is_file())
}

/// The Tauri CLI's arguments for the per-user NSIS installer: a release build of the app with `custom-protocol` and
/// `--locked`, bundled as NSIS only (the `bundle` section of `tauri.conf.json`: `currentUser`, no MSI, no updater
/// artifacts). `--no-binary-patching` leaves the built exe as cargo wrote it, so the portable exe dist ships is the
/// one inside the installer; nothing is signed.
pub fn installer_args() -> Vec<&'static str> {
    vec![
        "build",
        "--bundles",
        "nsis",
        "--features",
        "custom-protocol",
        "--ci",
        "--no-sign",
        "--no-binary-patching",
        "--",
        "--locked",
    ]
}

/// Where the bundler writes the NSIS installer.
pub fn installer_dir(root: &Path) -> PathBuf {
    app_target_dir(root).join("release").join("bundle").join("nsis")
}

/// Whether `name` is the installer of `version`.
pub fn is_installer(name: &str, version: &str) -> bool {
    name.starts_with(&format!("{INSTALLER_PRODUCT}_{version}_")) && name.ends_with("-setup.exe")
}

/// The one installer of `version` in `dir`.
pub fn find_installer(dir: &Path, version: &str) -> Result<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("the bundler wrote no {}", dir.display()))?
        .flatten()
        .filter(|e| is_installer(&e.file_name().to_string_lossy(), version))
        .map(|e| e.path())
        .collect();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => bail!("no {INSTALLER_PRODUCT}_{version}_*-setup.exe in {}", dir.display()),
        n => bail!("{n} installers of {version} in {}", dir.display()),
    }
}

/// Builds the NSIS installer with the Tauri CLI, in the app's target dir; returns it. An installer of the same
/// version left by an earlier run is removed first, so a failed bundle cannot pass for a fresh one.
pub fn build_installer(root: &Path, node: &Node, cli: &Path) -> Result<PathBuf> {
    let version = crate::manifests::workspace_version(root)?;
    let dir = installer_dir(root);
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            if is_installer(&e.file_name().to_string_lossy(), &version) {
                std::fs::remove_file(e.path()).with_context(|| format!("cannot remove {}", e.path().display()))?;
            }
        }
    }
    status(
        Command::new(&node.node)
            .arg(cli)
            .args(installer_args())
            .current_dir(root.join("crates/caster-app"))
            .env("CARGO_TARGET_DIR", app_target_dir(root)),
        "tauri build --bundles nsis (the per-user installer)",
    )?;
    find_installer(&dir, &version)
}

// ───────────────────────────── the `xtask ci` steps

fn exit_of(r: Result<()>, what: &str) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(what, &e),
    }
}

/// `app-npm`: `npm ci` when the lock changed.
pub fn ci_npm(root: &Path) -> ExitCode {
    match node() {
        Some(n) => exit_of(
            check_node_version(root, &n).and_then(|()| npm_ci_if_needed(root, &n)),
            "app-npm",
        ),
        None => fail("app-npm", &anyhow::anyhow!(NO_NODE)),
    }
}

/// `app-build`: the release build of the frontend and the crate.
pub fn ci_build(root: &Path) -> ExitCode {
    match node() {
        Some(n) => exit_of(build(root, &n, true).map(|_| ()), "app-build"),
        None => fail("app-build", &anyhow::anyhow!(NO_NODE)),
    }
}

/// `app-smoke`: the self-test of §6.4.
pub fn ci_smoke(root: &Path) -> ExitCode {
    match node() {
        Some(n) => exit_of(smoke(root, &n, false), "app-smoke"),
        None => fail("app-smoke", &anyhow::anyhow!(NO_NODE)),
    }
}

/// The versions of each package in a `Cargo.lock`, by name.
pub fn lock_versions(text: &str) -> Result<std::collections::BTreeMap<String, std::collections::BTreeSet<String>>> {
    let lock: toml::Table = toml::from_str(text).context("cannot parse a Cargo.lock")?;
    let mut m: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> = Default::default();
    for p in lock
        .get("package")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(n), Some(v)) = (
            p.get("name").and_then(toml::Value::as_str),
            p.get("version").and_then(toml::Value::as_str),
        ) {
            m.entry(n.to_string()).or_default().insert(v.to_string());
        }
    }
    Ok(m)
}

/// The semver-compatible range a version belongs to: `1` for `1.4.2`, `0.40` for `0.40.1`, `0.0.3` for `0.0.3`.
fn compat(version: &str) -> String {
    let parts: Vec<&str> = version.split(['.', '-', '+']).collect();
    match parts.as_slice() {
        ["0", "0", p, ..] => format!("0.0.{p}"),
        ["0", m, ..] => format!("0.{m}"),
        [major, ..] => (*major).to_string(),
        [] => String::new(),
    }
}

/// Every package both locks hold whose version differs within one semver-compatible range: the app's lock was
/// seeded from the root lock and must keep every pin caster has (docs/design/app.md §3.1). A different major (or
/// 0.x minor) that only Tauri's side needs is not a difference.
pub fn pin_differences(root_lock: &str, app_lock: &str) -> Result<Vec<String>> {
    let (r, a) = (lock_versions(root_lock)?, lock_versions(app_lock)?);
    let mut v = Vec::new();
    for (name, rv) in &r {
        let Some(av) = a.get(name) else { continue };
        for x in rv {
            let same_range: Vec<&String> = av.iter().filter(|y| compat(y) == compat(x)).collect();
            if !same_range.is_empty() && !same_range.contains(&x) {
                let app: Vec<&str> = same_range.iter().map(|s| s.as_str()).collect();
                v.push(format!("{name}: root {x}, app {}", app.join(", ")));
            }
        }
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_lock_matches_root_pins() {
        let root = crate::util::workspace_root();
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        let diff = pin_differences(&read("Cargo.lock"), &read(APP_LOCK)).unwrap();
        assert_eq!(
            diff,
            Vec::<String>::new(),
            "the app's lock moved a pin of the root lock"
        );
        // The pin the MSRV depends on (architecture §2) is in both.
        let app = lock_versions(&read(APP_LOCK)).unwrap();
        assert!(app["sysinfo"].contains("0.40.1"), "{:?}", app["sysinfo"]);

        // The comparison: a moved pin in one range is a difference; another range only the app needs is not.
        let lock = |pkgs: &[(&str, &str)]| {
            pkgs.iter()
                .map(|(n, v)| format!("[[package]]\nname = \"{n}\"\nversion = \"{v}\"\n"))
                .collect::<String>()
        };
        let base = lock(&[("serde", "1.0.200"), ("sysinfo", "0.40.1"), ("windows-sys", "0.59.0")]);
        let app = lock(&[
            ("serde", "1.0.229"),
            ("sysinfo", "0.40.1"),
            ("windows-sys", "0.59.0"),
            ("windows-sys", "0.61.2"),
            ("tauri", "2.12.5"),
        ]);
        assert_eq!(
            pin_differences(&base, &app).unwrap(),
            ["serde: root 1.0.200, app 1.0.229"]
        );
        assert_eq!(compat("0.0.3"), "0.0.3");
        assert_eq!(compat("0.40.1"), "0.40");
        assert_eq!(compat("2.12.5"), "2");
    }

    #[test]
    fn app_gate_runs_only_for_staged_app_paths() {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        assert!(!touches_app(&s(&["xtask/src/ci.rs", "docs/design/app.md", "apps.md"])));
        assert!(touches_app(&s(&["README.md", "app/src/App.svelte"])));
        assert!(touches_app(&s(&["crates/caster-app/src/lib.rs"])));
        assert!(touches_app(&s(&["crates\\caster-app\\Cargo.lock"])));
        assert!(!touches_app(&s(&["crates/caster-application/x"])));
        let a = app_cargo_args(Path::new("repo"), "clippy", &["--all-targets"]);
        assert_eq!(&a[..3], ["clippy", "--manifest-path", APP_MANIFEST]);
        assert_eq!(a[5], "--locked");
        assert_eq!(a.last().map(String::as_str), Some("--all-targets"));
    }

    #[test]
    fn app_smoke_checks_origin_csp_screens_and_written_files() {
        let demo = Path::new("C:/repo/build/app/demo");
        let good = serde_json::json!({
            "screens": [{"name": "project", "landmarks": 12, "cards": 1, "ms": 300, "ok": true}],
            "errors": [],
            "origin": "http://tauri.localhost",
            "csp_violations": [],
            "written": ["C:/repo/build/app/demo/app-data/window.json", "c:\\repo\\build\\app\\demo\\smoke-report.json"]
        });
        assert_eq!(smoke_problems(&good, demo, true, &[]), Vec::<String>::new());
        let with = |k: &str, v: serde_json::Value| {
            let mut r = good.clone();
            r[k] = v;
            r
        };
        let one = |r: &serde_json::Value, escaped: &[String]| {
            let p = smoke_problems(r, demo, true, escaped);
            assert_eq!(p.len(), 1, "{p:?}");
            p[0].clone()
        };
        assert!(one(&with("origin", "http://127.0.0.1:5173".into()), &[]).contains("custom-protocol"));
        assert!(one(&with("csp_violations", serde_json::json!(["style-src inline"])), &[]).contains("1 CSP"));
        assert!(one(&with("errors", serde_json::json!(["TypeError"])), &[]).contains("page errors"));
        assert!(one(&with("screens", serde_json::json!([])), &[]).contains("no Project screen"));
        let no_card = serde_json::json!([{"name": "project", "landmarks": 5, "cards": 0, "ok": true}]);
        assert!(one(&with("screens", no_card), &[]).contains("overview"));
        let launcher = serde_json::json!([{"name": "launcher", "landmarks": 5, "cards": 0, "ok": true}]);
        assert!(one(&with("screens", launcher), &[]).contains("did not open"));
        let outside = with(
            "written",
            serde_json::json!(["C:/Users/x/AppData/Local/caster/app/settings.json"]),
        );
        assert!(one(&outside, &[]).contains("1 file(s) written outside build/app/demo/"));
        assert!(one(&good, &["C:/x/caster-app.exe.WebView2/a".into()]).contains("outside"));
        assert!(!under("C:/repo/build/app/demo-other/x", demo));
        assert_eq!(smoke_problems(&good, demo, false, &[]).len(), 1, "a failed exit");
    }

    #[test]
    fn app_smoke_budget_records_open_and_destroyed_tray_samples() {
        let good = serde_json::json!({
            "memory_open": 123_000_000,
            "memory_open_private": 90_000_000,
            "memory_open_processes": [{
                "pid": 10, "name": "caster-app.exe", "role": "caster-app",
                "working_set_bytes": 40_000_000, "private_working_set_bytes": 35_000_000
            }],
            "memory_tray": 45_000_000,
            "memory_tray_private": 30_000_000,
            "memory_tray_processes": [{
                "pid": 10, "name": "caster-app.exe", "role": "caster-app",
                "working_set_bytes": 45_000_000, "private_working_set_bytes": 30_000_000
            }],
            "webview_destroyed": true,
            "app_window_reopens_from_tray": true
        });
        let text = budget_tsv(&good).unwrap();
        assert!(
            text.contains("private_working_set_bytes\tbudget_bytes\tworking_set_bytes_shared_pages_once_per_process")
        );
        assert!(text.contains("window_open\t90000000\t200000000\t123000000"));
        assert!(text.contains("tray_after_10s\t30000000\t60000000\t45000000\ttrue\ttrue"));
        let processes = budget_processes_tsv(&good).unwrap();
        assert!(processes.contains("window_open\t10\tcaster-app.exe\tcaster-app\t40000000\t35000000"));
        assert!(processes.contains("tray_after_10s\t10\tcaster-app.exe\tcaster-app\t45000000\t30000000"));
        assert!(budget_tsv(&serde_json::json!({})).is_err());
        let mut missing_reopen = good;
        missing_reopen["app_window_reopens_from_tray"] = serde_json::json!(false);
        assert!(budget_tsv(&missing_reopen).is_err());
    }

    #[test]
    fn app_without_node_fails_with_the_message() {
        let tmp = tempfile::tempdir().unwrap();
        let empty = std::env::join_paths([tmp.path()]).unwrap();
        assert_eq!(find_node(Some(&empty), &[]), None);
        assert!(NO_NODE.contains("docs/design/app.md §5.1") && NO_NODE.contains("cargo xtask app build"));

        let (node, npm) = if cfg!(windows) {
            ("node.exe", "npm.cmd")
        } else {
            ("node", "npm")
        };
        let dir = tmp.path().join("nodejs");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(node), b"").unwrap();
        assert_eq!(
            find_node(Some(&empty), std::slice::from_ref(&dir)),
            None,
            "node without npm is not enough"
        );
        std::fs::write(dir.join(npm), b"").unwrap();
        let found = find_node(Some(&empty), std::slice::from_ref(&dir)).unwrap();
        assert_eq!(found.npm, dir.join(npm));
    }

    #[test]
    fn app_node_version_meets_the_floor() {
        assert!(node_meets("v26.13.1", ">=22.12"));
        assert!(node_meets("v22.12.0", ">=22.12"));
        assert!(!node_meets("v22.11.9", ">=22.12"));
        assert!(!node_meets("v20.0.0", ">=22.12"));
        assert!(!node_meets("garbage", ">=22.12"));
        assert!(node_meets("v20.0.0", ""));
    }

    #[test]
    fn app_installer_is_found_by_version_and_built_by_the_npm_tauri_cli() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(tauri_cli(tmp.path()), None);
        let cli = tmp.path().join(TAURI_CLI);
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        std::fs::write(&cli, b"").unwrap();
        assert_eq!(tauri_cli(tmp.path()), Some(cli));
        assert_eq!(NO_TAURI_CLI, "skipped: tauri-cli not installed");

        let a = installer_args();
        assert_eq!(&a[..3], ["build", "--bundles", "nsis"]);
        for flag in ["--ci", "--no-sign", "--no-binary-patching"] {
            assert!(a.contains(&flag), "{flag}");
        }
        let features = a.iter().position(|x| *x == "--features").unwrap();
        assert_eq!(a[features + 1], "custom-protocol");
        assert_eq!(a[a.len() - 2..], ["--", "--locked"]);
        assert!(!a.iter().any(|x| x.contains("msi") || x.contains("updater")));

        assert!(is_installer("caster_0.1.0_x64-setup.exe", "0.1.0"));
        assert!(!is_installer("caster_0.1.0_x64-setup.exe", "0.1"));
        assert!(!is_installer("caster_0.0.9_x64-setup.exe", "0.1.0"));
        assert!(!is_installer("caster_0.1.0_x64_en-US.msi", "0.1.0"));
        let dir = tmp.path().join("nsis");
        assert!(find_installer(&dir, "0.1.0").is_err(), "no dir");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("caster_0.0.9_x64-setup.exe"), b"old").unwrap();
        assert!(find_installer(&dir, "0.1.0").is_err(), "only another version");
        std::fs::write(dir.join("caster_0.1.0_x64-setup.exe"), b"new").unwrap();
        assert_eq!(
            find_installer(&dir, "0.1.0").unwrap(),
            dir.join("caster_0.1.0_x64-setup.exe")
        );
        assert!(installer_dir(Path::new("r")).ends_with("release/bundle/nsis"));
        // The size budget (24 MB) needs full LTO and opt-level "z" since wave 6 (26.0 MB with thin LTO and "s",
        // 24.5 MB with full LTO and "s", 21.2 MB with full LTO and "z"), set in the profile.
        let manifest =
            std::fs::read_to_string(crate::util::workspace_root().join("crates/caster-app/Cargo.toml")).unwrap();
        assert!(
            manifest.contains("opt-level = \"z\"") && manifest.contains("lto = true"),
            "crates/caster-app/Cargo.toml [profile.release]"
        );
    }

    #[test]
    fn app_target_dir_sits_beside_the_workspace_target() {
        let root = Path::new("repo");
        assert_eq!(app_target_from(root, None), root.join("target").join("app"));
        assert_eq!(
            app_target_from(root, Some(OsStr::new("build/D9/target"))),
            root.join("build/D9/target-app")
        );
    }
}
