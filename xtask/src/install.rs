//! `xtask install`: installs `caster` and `caster-cockpit` from this checkout, then `caster-guard` in its own
//! invocation (cargo unifies features within one invocation, and the guard needs caster-policy without its
//! `primary` feature; architecture §2). `--plan` prints the commands without running them.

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

pub fn run(args: &InstallArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    for a in commands(&root, args) {
        println!("cargo {}", a.join(" "));
        if args.plan {
            continue;
        }
        let mut cmd: Command = cargo();
        let status = cmd.current_dir(&root).args(&a).status();
        match status {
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
}
