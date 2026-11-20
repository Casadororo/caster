//! `xtask dist`: the release binaries, built on this machine (architecture §18). caster is private and
//! distributed from source; `dist` uploads nothing anywhere. It
//!
//! 1. builds `caster`, `caster-cockpit` and `caster-engine` in release (`cargo build --release --locked -p caster
//!    -p caster-cockpit -p caster-engine --bins`);
//! 2. builds `caster-guard` alone, in release, with the home, cargo home and checkout paths remapped (the build
//!    of `xtask guard-scan`, in `<target>/guard-scan`; architecture §2, feature unification);
//! 3. scans those binaries as guard-scan does: the guard for every leak term (GS001), `caster` for the
//!    `canary-endpoint` marker (GS002). With a finding it writes nothing;
//! 4. builds the desktop app when Node is present (docs/design/app.md §5.7): the frontend and `caster-app` in
//!    release with `custom-protocol` (the **portable exe**), then, when the Tauri CLI 2 that `npm ci` installs from
//!    `app/package.json` is there, the per-user **NSIS installer** (`caster_<version>_x64-setup.exe`). Without Node
//!    it says `app: skipped: node not installed`; without the CLI, `installer: skipped: tauri-cli not installed`;
//! 5. checks the app's sizes against the budget of app.md §5.9 (portable exe 24 MB or less, installer 10 MB or
//!    less, 1 MB = 1,000,000 bytes). Over budget it writes nothing (DIST001);
//! 6. copies the binaries (and the app's files) to `build/dist/caster-<version>-<host target>/`, replacing what an
//!    earlier run wrote there, and writes `build/dist/sha256sums.txt` in `sha256sum` format;
//! 7. runs the README quickstart against a fresh fixture repository with those binaries first on `PATH`
//!    (`--no-smoke` skips it).
//!
//! `sh scripts/install.sh --dist build/dist` (or `./scripts/install.ps1 -Dist build\dist`) checks the sums and
//! installs the CLI binaries; the app is installed by running the installer, by copying `caster-app.exe`
//! beside `caster.exe`, or with `cargo xtask install --app`. `build/` is gitignored.

use crate::util::{EXIT_FINDINGS, Finding, cargo, fail, output, report, root_or_default, sh_program, target_dir};
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The output dir, relative to the root.
pub const DIST_DIR: &str = "build/dist";
/// The checksum file in the output dir.
pub const SUMS: &str = "sha256sums.txt";
/// The binaries of a release, by package (each package's binary has its name).
pub const BINARIES: &[&str] = &["caster", "caster-cockpit", "caster-engine", "caster-guard"];
/// The portable app exe's budget in bytes (docs/design/app.md §5.9: 24 MB or less).
pub const PORTABLE_MAX: u64 = 24_000_000;
/// The installer's budget in bytes (app.md §5.9: 10 MB or less).
pub const INSTALLER_MAX: u64 = 10_000_000;
/// What dist says when Node is missing (app.md §5.5).
pub const NO_NODE_SKIP: &str = "skipped: node not installed";

#[derive(Debug, Clone, Default, clap::Args)]
pub struct DistArgs {
    /// The output dir; defaults to build/dist under the root. It may hold only what an earlier run wrote.
    #[arg(long, value_name = "DIR")]
    pub out: Option<PathBuf>,
    /// Skip the README quickstart run with the built binaries.
    #[arg(long)]
    pub no_smoke: bool,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// One file written to the output dir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistFile {
    /// The path relative to the output dir, with `/`.
    pub rel: String,
    pub bytes: u64,
    pub sha256: String,
}

/// The name of a build's dir: `caster-<version>-<target>`.
pub fn dist_name(version: &str, target: &str) -> String {
    format!("caster-{version}-{target}")
}

/// The host target triple, from `rustc -vV`.
pub fn host_target() -> Result<String> {
    let rustc = std::env::var_os("RUSTC")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "rustc".into());
    let text = output(Command::new(rustc).arg("-vV"), "rustc -vV")?;
    text.lines()
        .find_map(|l| l.strip_prefix("host: "))
        .map(|h| h.trim().to_string())
        .context("rustc -vV names no host")
}

/// The `sha256sum` text of `files`: `<hex>  <rel>` per line, in path order.
pub fn sums_text(files: &[DistFile]) -> String {
    let mut sorted: Vec<&DistFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.rel.cmp(&b.rel));
    sorted.iter().map(|f| format!("{}  {}\n", f.sha256, f.rel)).collect()
}

/// Empties `out` of what an earlier run wrote (`caster-*` dirs and the sums file) and refuses when it holds
/// anything else, so that a mistaken `--out` cannot delete unrelated files.
fn clear_out(out: &Path) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(out) else {
        return Ok(());
    };
    let mut ours = Vec::new();
    for e in entries {
        let e = e.with_context(|| format!("cannot list {}", out.display()))?;
        let name = e.file_name().to_string_lossy().into_owned();
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
        if (is_dir && name.starts_with("caster-")) || (!is_dir && name == SUMS) {
            ours.push((e.path(), is_dir));
        } else {
            bail!(
                "{} holds {name}, which xtask dist did not write; choose an empty --out",
                out.display()
            );
        }
    }
    for (path, is_dir) in ours {
        let removed = if is_dir {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        removed.with_context(|| format!("cannot remove {}", path.display()))?;
    }
    Ok(())
}

/// Writes a build to `out`: the `binaries` under `<out>/<name>/`, keeping their file names, and the sums file.
/// Whatever an earlier run wrote to `out` is removed first.
pub fn write_dist(out: &Path, name: &str, binaries: &[PathBuf]) -> Result<Vec<DistFile>> {
    clear_out(out)?;
    let dir = out.join(name);
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let mut files = Vec::new();
    for src in binaries {
        let file = src
            .file_name()
            .with_context(|| format!("{} names no file", src.display()))?;
        let bytes = std::fs::read(src).with_context(|| format!("cannot read {}", src.display()))?;
        let dst = dir.join(file);
        std::fs::write(&dst, &bytes).with_context(|| format!("cannot write {}", dst.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755))
                .with_context(|| format!("cannot chmod {}", dst.display()))?;
        }
        files.push(DistFile {
            rel: format!("{name}/{}", file.to_string_lossy()),
            bytes: bytes.len() as u64,
            sha256: hex::encode(Sha256::digest(&bytes)),
        });
    }
    let sums = out.join(SUMS);
    std::fs::write(&sums, sums_text(&files)).with_context(|| format!("cannot write {}", sums.display()))?;
    Ok(files)
}

/// Builds `caster`, `caster-cockpit` and `caster-engine` in release, in one invocation, and returns their paths.
fn build_release(root: &Path) -> Result<Vec<PathBuf>> {
    let mut cmd = cargo();
    cmd.current_dir(root).args([
        "build",
        "--release",
        "--locked",
        "-p",
        "caster",
        "-p",
        "caster-cockpit",
        "-p",
        "caster-engine",
        "--bins",
    ]);
    println!("dist: building caster, caster-cockpit and caster-engine (release)");
    output(
        &mut cmd,
        "cargo build --release -p caster -p caster-cockpit -p caster-engine",
    )?;
    let release = target_dir(root).join("release");
    Ok(BINARIES[..BINARIES.len() - 1]
        .iter()
        .map(|b| release.join(format!("{b}{}", std::env::consts::EXE_SUFFIX)))
        .collect())
}

/// What dist built of the desktop app: the portable exe and the installer when they were built, and one line per
/// part it skipped, with the reason.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppBuild {
    pub portable: Option<PathBuf>,
    pub installer: Option<PathBuf>,
    pub skipped: Vec<String>,
}

impl AppBuild {
    /// Nothing built: Node is missing.
    pub fn without_node() -> Self {
        Self {
            skipped: vec![format!("app: {NO_NODE_SKIP}")],
            ..Self::default()
        }
    }

    /// The files to ship, in order: the portable exe, then the installer.
    pub fn files(&self) -> Vec<PathBuf> {
        self.portable.iter().chain(&self.installer).cloned().collect()
    }
}

/// Builds the app (§5.7): nothing without Node; the portable exe with Node; the installer too when the Tauri CLI is
/// installed (by `npm ci`, from `app/package.json`).
fn build_app(root: &Path) -> Result<AppBuild> {
    let Some(node) = crate::app::node() else {
        return Ok(AppBuild::without_node());
    };
    println!("dist: building the desktop app (release, custom-protocol)");
    let mut app = AppBuild {
        portable: Some(crate::app::compile(root, &node, true)?),
        ..AppBuild::default()
    };
    match crate::app::tauri_cli(root) {
        Some(cli) => {
            println!("dist: building the per-user NSIS installer");
            app.installer = Some(crate::app::build_installer(root, &node, &cli)?);
        }
        None => app.skipped.push(format!("installer: {}", crate::app::NO_TAURI_CLI)),
    }
    Ok(app)
}

/// DIST001 for each of the app's files over its budget of app.md §5.9.
pub fn size_findings(app: &AppBuild) -> Result<Vec<Finding>> {
    let mut v = Vec::new();
    for (path, max, what) in [
        (&app.portable, PORTABLE_MAX, "the portable caster-app exe"),
        (&app.installer, INSTALLER_MAX, "the NSIS installer"),
    ] {
        let Some(path) = path else { continue };
        let bytes = std::fs::metadata(path)
            .with_context(|| format!("cannot read {}", path.display()))?
            .len();
        v.extend(over_budget(path, bytes, max, what));
    }
    Ok(v)
}

/// DIST001 when `bytes` is over `max`.
pub fn over_budget(path: &Path, bytes: u64, max: u64, what: &str) -> Option<Finding> {
    (bytes > max).then(|| {
        Finding::file(
            path.display().to_string(),
            "DIST001",
            format!(
                "{what} is {}, over its budget of {} (docs/design/app.md §5.9)",
                mb(bytes),
                mb(max)
            ),
        )
    })
}

/// Bytes as decimal megabytes with two decimals: `12.35 MB`.
pub fn mb(bytes: u64) -> String {
    format!("{:.2} MB", bytes as f64 / 1_000_000.0)
}

/// What [`build_and_write`] did: the scan or the size check found something and nothing was written, or the
/// build's dir name, its files and what was skipped of the app.
enum Built {
    Refused(Vec<Finding>),
    Written(String, Vec<DistFile>, Vec<String>),
}

/// Builds and scans the binaries, builds the app and checks its sizes, then writes everything when both are clean.
fn build_and_write(root: &Path, out: &Path) -> Result<Built> {
    let version = crate::manifests::workspace_version(root)?;
    let target = host_target()?;
    let mut binaries = build_release(root)?;
    let guard = crate::guard_scan::build_guard(root)?;
    let scan = crate::guard_scan::GuardScanArgs {
        guard: Some(guard.clone()),
        caster: Some(binaries[0].clone()),
        root: Some(root.to_path_buf()),
        ..Default::default()
    };
    let (findings, summary) = crate::guard_scan::run_at(root, &scan)?;
    println!("dist: scanned ({summary})");
    if !findings.is_empty() {
        return Ok(Built::Refused(findings));
    }
    binaries.push(guard);
    let app = build_app(root)?;
    for line in &app.skipped {
        println!("dist: {line}");
    }
    let over = size_findings(&app)?;
    if !over.is_empty() {
        return Ok(Built::Refused(over));
    }
    binaries.extend(app.files());
    let name = dist_name(&version, &target);
    let files = write_dist(out, &name, &binaries)?;
    Ok(Built::Written(name, files, app.skipped))
}

/// Runs the README quickstart with the binaries of `bins` first on `PATH`.
fn smoke(root: &Path, bins: &Path) -> Result<()> {
    let sh = sh_program().context("no POSIX sh found (Git Bash on Windows); run with --no-smoke to skip")?;
    println!("dist: smoke: the README quickstart with these binaries");
    let status = Command::new(sh)
        .current_dir(root)
        .arg("scripts/readme-quickstart.sh")
        .arg("README.md")
        .arg(bins)
        .status()
        .context("cannot run scripts/readme-quickstart.sh")?;
    if !status.success() {
        bail!("the README quickstart failed with the dist binaries ({status})");
    }
    Ok(())
}

pub fn run(args: &DistArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    let out = args.out.clone().unwrap_or_else(|| root.join(DIST_DIR));
    let (name, files, skipped) = match build_and_write(&root, &out) {
        Ok(Built::Written(name, files, skipped)) => (name, files, skipped),
        Ok(Built::Refused(findings)) => {
            println!(
                "dist: the scan or the size check failed, so nothing was written to {}",
                out.display()
            );
            return report("dist", findings, "");
        }
        Err(e) => return fail("dist", &e),
    };
    println!("dist: {}", out.join(&name).display());
    let w = files.iter().map(|f| f.rel.len()).max().unwrap_or(0);
    for f in &files {
        println!(
            "  {:<w$}  {:>10} bytes  {:>9}  sha256 {}",
            f.rel,
            f.bytes,
            mb(f.bytes),
            f.sha256
        );
    }
    for line in &skipped {
        println!("dist: {line}");
    }
    println!("dist: {} written; nothing was uploaded", out.join(SUMS).display());
    if !args.no_smoke
        && let Err(e) = smoke(&root, &out.join(&name))
    {
        eprintln!("dist: {e:#}; the binaries are written but must not be installed");
        return ExitCode::from(EXIT_FINDINGS);
    }
    report("dist", Vec::new(), &format!("{name}, {} files", files.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_bins(dir: &Path) -> Vec<PathBuf> {
        BINARIES
            .iter()
            .map(|b| {
                let p = dir.join(format!("{b}{}", std::env::consts::EXE_SUFFIX));
                std::fs::write(&p, format!("binary {b}")).unwrap();
                p
            })
            .collect()
    }

    #[test]
    fn dist_writes_binaries_and_sums_in_one_dir_per_build() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("release");
        std::fs::create_dir_all(&src).unwrap();
        let bins = fake_bins(&src);
        let out = tmp.path().join("dist");
        let name = dist_name("0.1.0", "x86_64-unknown-linux-gnu");
        assert_eq!(name, "caster-0.1.0-x86_64-unknown-linux-gnu");

        let files = write_dist(&out, &name, &bins).unwrap();
        let exe = std::env::consts::EXE_SUFFIX;
        let rels: Vec<&str> = files.iter().map(|f| f.rel.as_str()).collect();
        assert_eq!(
            rels,
            [
                format!("{name}/caster{exe}"),
                format!("{name}/caster-cockpit{exe}"),
                format!("{name}/caster-engine{exe}"),
                format!("{name}/caster-guard{exe}")
            ]
        );
        for (f, b) in files.iter().zip(BINARIES) {
            let bytes = std::fs::read(out.join(&f.rel)).unwrap();
            assert_eq!(bytes, format!("binary {b}").into_bytes());
            assert_eq!(f.bytes, bytes.len() as u64);
            assert_eq!(f.sha256, hex::encode(Sha256::digest(&bytes)));
        }
        let sums = std::fs::read_to_string(out.join(SUMS)).unwrap();
        let lines: Vec<&str> = sums.lines().collect();
        assert_eq!(lines.len(), 4);
        let mut by_path = files.clone();
        by_path.sort_by(|a, b| a.rel.cmp(&b.rel));
        for (line, f) in lines.iter().zip(&by_path) {
            assert_eq!(*line, format!("{}  {}", f.sha256, f.rel));
            assert_eq!(f.sha256.len(), 64);
        }
        let mut top: Vec<String> = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        top.sort();
        assert_eq!(top, [name.clone(), SUMS.to_string()]);
    }

    #[test]
    fn dist_lists_the_app_files_in_the_sums_and_checks_their_budgets() {
        let tmp = tempfile::tempdir().unwrap();
        let mut bins = fake_bins(tmp.path());
        let exe = std::env::consts::EXE_SUFFIX;
        let app = AppBuild {
            portable: Some(tmp.path().join(format!("caster-app{exe}"))),
            installer: Some(tmp.path().join("caster_0.1.0_x64-setup.exe")),
            skipped: Vec::new(),
        };
        for f in app.files() {
            std::fs::write(&f, b"app").unwrap();
        }
        assert_eq!(size_findings(&app).unwrap(), Vec::new());
        bins.extend(app.files());
        let name = dist_name("0.1.0", "x86_64-pc-windows-msvc");
        let out = tmp.path().join("dist");
        write_dist(&out, &name, &bins).unwrap();
        let sums = std::fs::read_to_string(out.join(SUMS)).unwrap();
        for file in [format!("caster-app{exe}"), "caster_0.1.0_x64-setup.exe".to_string()] {
            assert!(out.join(&name).join(&file).is_file(), "{file}");
            assert!(sums.lines().any(|l| l.ends_with(&format!("  {name}/{file}"))), "{sums}");
        }
        assert_eq!(sums.lines().count(), BINARIES.len() + 2);

        // The budgets: at the limit passes, one byte over fails, each with its own limit.
        let p = Path::new("caster-app.exe");
        assert!(over_budget(p, PORTABLE_MAX, PORTABLE_MAX, "x").is_none());
        let f = over_budget(p, PORTABLE_MAX + 1, PORTABLE_MAX, "the portable caster-app exe").unwrap();
        assert_eq!(f.rule, "DIST001");
        assert!(
            f.message.contains("24.00 MB") && f.message.contains("§5.9"),
            "{}",
            f.message
        );
        assert!(over_budget(p, INSTALLER_MAX + 1, INSTALLER_MAX, "the NSIS installer").is_some());
        assert_eq!((PORTABLE_MAX, INSTALLER_MAX), (24_000_000, 10_000_000));
        assert_eq!(mb(12_345_678), "12.35 MB");
        // A file one byte over (set_len, so nothing is written) fails the check, and only that file.
        let big = AppBuild {
            installer: Some(tmp.path().join("big-setup.exe")),
            ..app.clone()
        };
        std::fs::File::create(big.installer.as_ref().unwrap())
            .unwrap()
            .set_len(INSTALLER_MAX + 1)
            .unwrap();
        let found = size_findings(&big).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].path.ends_with("big-setup.exe") && found[0].message.contains("installer"));

        // Without Node nothing of the app is built, and dist says why.
        let none = AppBuild::without_node();
        assert!(none.files().is_empty());
        assert_eq!(none.skipped, ["app: skipped: node not installed"]);
        assert_eq!(size_findings(&none).unwrap(), Vec::new());
    }

    #[test]
    fn dist_replaces_an_earlier_build_and_refuses_a_foreign_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let bins = fake_bins(tmp.path());
        let out = tmp.path().join("dist");
        write_dist(&out, &dist_name("0.0.9", "x86_64-pc-windows-msvc"), &bins).unwrap();
        let name = dist_name("0.1.0", "x86_64-pc-windows-msvc");
        write_dist(&out, &name, &bins).unwrap();
        assert!(!out.join("caster-0.0.9-x86_64-pc-windows-msvc").exists());
        let sums = std::fs::read_to_string(out.join(SUMS)).unwrap();
        assert!(sums.lines().all(|l| l.contains(&name)), "{sums}");

        std::fs::write(out.join("notes.txt"), "mine").unwrap();
        let e = write_dist(&out, &name, &bins).unwrap_err();
        assert!(format!("{e:#}").contains("notes.txt"), "{e:#}");
        assert!(out.join(&name).is_dir(), "a refusal removes nothing");
    }
}
