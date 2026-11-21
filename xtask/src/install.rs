//! `xtask install`: installs `caster`, `caster-cockpit` and `caster-engine` from this checkout, then `caster-guard`
//! in its own invocation (cargo unifies features within one invocation, and the guard needs caster-policy without its
//! `primary` feature; architecture §2). The guard is built with the path remapping of `xtask guard-scan`, so no
//! home, cargo home or checkout path of this machine ends up in its panic strings. `--plan` prints the commands
//! without running them.
//!
//! `--app` adds the desktop app (docs/design/app.md §5.7): before installing anything it builds the frontend and
//! `caster-app` in release with `custom-protocol` (it needs Node, and fails with the message of app.md §5.5
//! without it), then copies `caster-app` into the dir where `caster` was installed (`<install root>/bin`), so
//! `caster app` finds it beside its own executable.

use crate::util::{EXIT_ERROR, cargo, root_or_default};
use anyhow::{Context, Result, bail};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The packages installed, in order, each by its own `cargo install`.
pub const PACKAGES: &[&str] = &["caster", "caster-cockpit", "caster-engine", "caster-guard"];

#[derive(Debug, Clone, Default, clap::Args)]
pub struct InstallArgs {
    /// Print the commands instead of running them.
    #[arg(long)]
    pub plan: bool,
    /// Reinstall even when the same version is installed.
    #[arg(long)]
    pub force: bool,
    /// Install into this dir (cargo install --root) instead of cargo's default.
    #[arg(long = "install-root", value_name = "DIR")]
    pub install_root: Option<PathBuf>,
    /// Also build the desktop app (release, custom-protocol; needs Node) and put caster-app beside caster.
    #[arg(long)]
    pub app: bool,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// The `cargo install` arguments for each package.
pub fn commands(root: &Path, args: &InstallArgs) -> Vec<Vec<String>> {
    PACKAGES
        .iter()
        .map(|pkg| {
            let mut a = vec![
                "install".to_string(),
                "--path".to_string(),
                root.join("crates").join(pkg).display().to_string(),
                "--locked".to_string(),
            ];
            if args.force {
                a.push("--force".to_string());
            }
            if let Some(dir) = &args.install_root {
                a.push("--root".to_string());
                a.push(dir.display().to_string());
            }
            a
        })
        .collect()
}

/// The variables a package's `cargo install` sets: for the guard, its rustc flags with the paths remapped
/// (`CARGO_ENCODED_RUSTFLAGS`, which takes the place of `RUSTFLAGS`); nothing for the others.
pub fn env_for(root: &Path, package: &str) -> Vec<(String, String)> {
    if package == "caster-guard" {
        vec![(
            "CARGO_ENCODED_RUSTFLAGS".to_string(),
            crate::guard_scan::guard_rustflags(root).join("\u{1f}"),
        )]
    } else {
        Vec::new()
    }
}

/// The variables that decide where `cargo install` puts binaries when `--root` is not given.
#[derive(Debug, Clone, Default)]
pub struct InstallEnv {
    pub cargo_install_root: Option<OsString>,
    pub cargo_home: Option<OsString>,
    pub home: Option<OsString>,
}

impl InstallEnv {
    pub fn from_env() -> Self {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
        Self {
            cargo_install_root: var("CARGO_INSTALL_ROOT"),
            cargo_home: var("CARGO_HOME"),
            home: var("HOME").or_else(|| var("USERPROFILE")),
        }
    }
}

/// The dir `cargo install` puts binaries in, in cargo's order: `--root` (relative to `root`, where cargo runs),
/// `CARGO_INSTALL_ROOT`, `CARGO_HOME`, then `~/.cargo`; each with `bin` appended. An `install.root` in cargo's own
/// config is not read: [`copy_app`] then finds no `caster` there and says to pass `--install-root`.
pub fn bin_dir(root: &Path, install_root: Option<&Path>, env: &InstallEnv) -> Option<PathBuf> {
    let base = match install_root {
        Some(dir) => root.join(dir),
        None => env
            .cargo_install_root
            .as_ref()
            .or(env.cargo_home.as_ref())
            .map(PathBuf::from)
            .or_else(|| env.home.as_ref().map(|h| Path::new(h).join(".cargo")))?,
    };
    Some(base.join("bin"))
}

/// Copies the built app into `bin`, beside the installed `caster`; returns the copy. Refuses when `bin` holds no
/// `caster`, since `caster app` looks beside its own executable.
pub fn copy_app(exe: &Path, bin: &Path) -> Result<PathBuf> {
    let suffix = std::env::consts::EXE_SUFFIX;
    let caster = bin.join(format!("caster{suffix}"));
    if !caster.is_file() {
        bail!(
            "no {} after cargo install; if cargo's config sets install.root, pass --install-root",
            caster.display()
        );
    }
    let dst = bin.join(format!("caster-app{suffix}"));
    std::fs::copy(exe, &dst).with_context(|| {
        format!(
            "cannot copy {} to {} (if caster-app is running, close it and retry)",
            exe.display(),
            dst.display()
        )
    })?;
    Ok(dst)
}

pub fn run(args: &InstallArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    let mut app_exe = None;
    if args.app {
        let Some(node) = crate::app::node() else {
            eprintln!("{}", crate::app::NO_NODE);
            return ExitCode::from(EXIT_ERROR);
        };
        println!("cargo xtask app: the frontend and caster-app, release, --features custom-protocol");
        if !args.plan {
            match crate::app::compile(&root, &node, true) {
                Ok(exe) => app_exe = Some(exe),
                Err(e) => return crate::util::fail("install", &e),
            }
        }
    }
    for (a, pkg) in commands(&root, args).iter().zip(PACKAGES) {
        let env = env_for(&root, pkg);
        let shown: String = env
            .iter()
            .map(|(k, v)| format!("{k}=\"{}\" ", v.replace('\u{1f}', " ")))
            .collect();
        println!("{shown}cargo {}", a.join(" "));
        if args.plan {
            continue;
        }
        let mut cmd: Command = cargo();
        cmd.current_dir(&root).args(a);
        if !env.is_empty() {
            cmd.env_remove("RUSTFLAGS");
        }
        for (k, v) in &env {
            cmd.env(k, v);
        }
        match cmd.status() {
            Ok(s) if s.success() => {}
            Ok(s) => {
                eprintln!("install: cargo install failed ({s})");
                return ExitCode::from(crate::util::EXIT_ERROR);
            }
            Err(e) => {
                eprintln!("install: cannot run cargo: {e}");
                return ExitCode::from(crate::util::EXIT_ERROR);
            }
        }
    }
    if args.app {
        let Some(bin) = bin_dir(&root, args.install_root.as_deref(), &InstallEnv::from_env()) else {
            eprintln!("install: cannot tell where cargo installed caster; pass --install-root");
            return ExitCode::from(EXIT_ERROR);
        };
        let Some(exe) = app_exe else {
            println!("copy caster-app beside caster in {}", bin.display());
            return ExitCode::SUCCESS;
        };
        match copy_app(&exe, &bin) {
            Ok(dst) => println!("install: {} (caster app finds it beside caster)", dst.display()),
            Err(e) => return crate::util::fail("install", &e),
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_installs_the_guard_in_its_own_invocation() {
        let root = Path::new("/w");
        let args = InstallArgs {
            force: true,
            install_root: Some(PathBuf::from("/opt/x")),
            ..InstallArgs::default()
        };
        let c = commands(root, &args);
        assert_eq!(c.len(), 4);
        for (cmd, pkg) in c.iter().zip(PACKAGES) {
            assert_eq!(cmd[0], "install");
            assert_eq!(Path::new(&cmd[2]), root.join("crates").join(pkg));
            assert!(cmd.contains(&"--locked".to_string()) && cmd.contains(&"--force".to_string()));
            assert_eq!(
                cmd[cmd.len() - 2..],
                ["--root".to_string(), Path::new("/opt/x").display().to_string()]
            );
        }
        assert_eq!(
            PACKAGES.last(),
            Some(&"caster-guard"),
            "the guard comes last, on its own"
        );
    }

    #[test]
    fn install_app_puts_caster_app_beside_the_installed_caster() {
        let root = Path::new("/w");
        let env = InstallEnv {
            cargo_install_root: Some("/cir".into()),
            cargo_home: Some("/ch".into()),
            home: Some("/h".into()),
        };
        let dir = |r: Option<&str>, e: &InstallEnv| bin_dir(root, r.map(Path::new), e).unwrap();
        assert_eq!(dir(Some("build/x/inst"), &env), root.join("build/x/inst").join("bin"));
        assert_eq!(dir(None, &env), Path::new("/cir").join("bin"));
        let e = InstallEnv {
            cargo_install_root: None,
            ..env.clone()
        };
        assert_eq!(dir(None, &e), Path::new("/ch").join("bin"));
        let e = InstallEnv { cargo_home: None, ..e };
        assert_eq!(dir(None, &e), Path::new("/h").join(".cargo").join("bin"));
        assert_eq!(bin_dir(root, None, &InstallEnv::default()), None);

        let tmp = tempfile::tempdir().unwrap();
        let suffix = std::env::consts::EXE_SUFFIX;
        let exe = tmp.path().join(format!("built-app{suffix}"));
        std::fs::write(&exe, b"app").unwrap();
        let bin = tmp.path().join("inst").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let e = copy_app(&exe, &bin).unwrap_err();
        assert!(format!("{e:#}").contains("--install-root"), "{e:#}");
        assert!(
            !bin.join(format!("caster-app{suffix}")).exists(),
            "no copy without caster"
        );
        std::fs::write(bin.join(format!("caster{suffix}")), b"cli").unwrap();
        let dst = copy_app(&exe, &bin).unwrap();
        // `caster app` looks for exactly this file beside its own executable.
        assert_eq!(dst, bin.join(format!("caster-app{suffix}")));
        assert_eq!(std::fs::read(&dst).unwrap(), b"app");

        // --app adds no package to cargo install: the app is not a member of the root workspace.
        let args = InstallArgs {
            app: true,
            ..InstallArgs::default()
        };
        assert_eq!(commands(root, &args).len(), PACKAGES.len());
    }

    #[test]
    fn install_app_is_the_command_caster_app_names_when_the_app_is_missing() {
        use clap::Parser;
        let src = std::fs::read_to_string(crate::util::workspace_root().join("crates/caster/src/app.rs")).unwrap();
        let start = src.find("pub const NOT_FOUND").expect("NOT_FOUND");
        let not_found = &src[start..start + src[start..].find("\";").unwrap()];
        for named in ["`cargo xtask install --app`", "`cargo xtask app build`"] {
            assert!(not_found.contains(named), "{not_found}");
        }
        let cli = crate::Cli::try_parse_from(["xtask", "install", "--app", "--install-root", "build/x/inst"]).unwrap();
        match cli.command {
            crate::Cmd::Install(a) => {
                assert!(a.app);
                assert_eq!(a.install_root, Some(PathBuf::from("build/x/inst")));
            }
            other => panic!("{other:?}"),
        }
        assert!(crate::Cli::try_parse_from(["xtask", "app", "build"]).is_ok());
    }

    #[test]
    fn install_remaps_paths_for_the_guard_only() {
        let root = Path::new("/w/caster");
        for pkg in &PACKAGES[..PACKAGES.len() - 1] {
            assert!(env_for(root, pkg).is_empty(), "{pkg}");
        }
        let env = env_for(root, "caster-guard");
        assert_eq!(env.len(), 1);
        assert_eq!(env[0].0, "CARGO_ENCODED_RUSTFLAGS");
        let flags: Vec<&str> = env[0].1.split('\u{1f}').collect();
        let source = format!("--remap-path-prefix={}=/src", root.display());
        assert_eq!(flags.last().copied(), Some(source.as_str()));
    }
}
