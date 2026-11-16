//! `xtask app`: the desktop app's build steps (docs/design/app.md §5.4, §5.5).
//!
//! | Subcommand | Does |
//! |---|---|
//! | `app build [--release]` | `npm ci` when the lock changed, `npm run build`, the app's cargo build with `custom-protocol`, `--write-ipc`, `app gen`, `npm run check` |
//! | `app gen [--check]` | the TypeScript generator of §3.7 (`xtask/src/tsgen.rs`); `--check` writes nothing and fails on drift (APP001) |
//! | `app run` | builds when the app is missing, then starts the debug app |
//!
//! Every subcommand that needs Node fails without it, exit 2, with the message of §5.5; `app gen` needs no Node.
//! The app is its own cargo workspace and builds into its own target dir ([`app_target_dir`]), so it never
//! invalidates the main workspace's fingerprints.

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
}

pub fn run(args: &AppArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    match &args.cmd {
        AppCmd::Gen { check } => gen_step(&root, *check),
        AppCmd::Build { release } => with_node(|node| build(&root, node, *release).map(|_| ())),
        AppCmd::Run => with_node(|node| run_app(&root, node)),
    }
}

/// Runs `f` with Node found, or fails with the message of §5.5.
fn with_node(f: impl FnOnce(&Node) -> Result<()>) -> ExitCode {
    let Some(node) = find_node(std::env::var_os("PATH").as_deref(), &default_node_dirs()) else {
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

/// The whole build of §5.4; returns the built exe.
pub fn build(root: &Path, node: &Node, release: bool) -> Result<PathBuf> {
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
    let exe = app_exe(root, release);
    let ipc_data = target.join("ipc-data");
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn app_target_dir_sits_beside_the_workspace_target() {
        let root = Path::new("repo");
        assert_eq!(app_target_from(root, None), root.join("target").join("app"));
        assert_eq!(
            app_target_from(root, Some(OsStr::new("build/D9/target"))),
            root.join("build/D9/target-app")
        );
    }
}
