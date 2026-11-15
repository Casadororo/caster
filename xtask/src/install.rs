//! `xtask install`: installs `caster` and `caster-cockpit` from this checkout, then `caster-guard` in its own
//! invocation (cargo unifies features within one invocation, and the guard needs caster-policy without its
//! `primary` feature; architecture §2). The guard is built with the path remapping of `xtask guard-scan`, so no
//! home, cargo home or checkout path of this machine ends up in its panic strings. `--plan` prints the commands
//! without running them.

use crate::util::{cargo, root_or_default};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The packages installed, in order, each by its own `cargo install`.
pub const PACKAGES: &[&str] = &["caster", "caster-cockpit", "caster-guard"];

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

pub fn run(args: &InstallArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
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
        assert_eq!(c.len(), 3);
        for (cmd, pkg) in c.iter().zip(PACKAGES) {
            assert_eq!(cmd[0], "install");
            assert_eq!(Path::new(&cmd[2]), root.join("crates").join(pkg));
            assert!(cmd.contains(&"--locked".to_string()) && cmd.contains(&"--force".to_string()));
            assert_eq!(
                cmd[cmd.len() - 2..],
                ["--root".to_string(), Path::new("/opt/x").display().to_string()]
            );
        }
        assert_eq!(PACKAGES[2], "caster-guard");
    }

    #[test]
    fn install_remaps_paths_for_the_guard_only() {
        let root = Path::new("/w/caster");
        for pkg in &PACKAGES[..2] {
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
