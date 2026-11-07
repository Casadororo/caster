//! `caster cockpit [args]`: runs the `caster-cockpit` binary found next to this executable, else on PATH.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The cockpit binary's file name on this platform.
fn cockpit_file() -> String {
    format!("caster-cockpit{}", std::env::consts::EXE_SUFFIX)
}

/// The cockpit binary: next to `exe` first, then the first match in the `path` list (`PATH`).
pub fn find_cockpit(exe: Option<&Path>, path: Option<&OsStr>) -> Option<PathBuf> {
    let file = cockpit_file();
    let beside = exe.and_then(Path::parent).map(|d| d.join(&file));
    beside
        .into_iter()
        .chain(path.into_iter().flat_map(std::env::split_paths).map(|d| d.join(&file)))
        .find(|p| p.is_file())
}

/// Runs the cockpit with `args` and exits with its code. On unix the process is replaced; elsewhere the child
/// runs to completion with the same stdio.
pub fn cockpit_main(args: &[OsString]) -> ExitCode {
    let exe = std::env::current_exe().ok();
    let path = std::env::var_os("PATH");
    let Some(bin) = find_cockpit(exe.as_deref(), path.as_deref()) else {
        eprintln!(
            "caster: {} not found next to caster or on PATH; install it with `cargo xtask install`",
            cockpit_file()
        );
        return ExitCode::from(4);
    };
    let mut cmd = Command::new(&bin);
    cmd.args(args);
    run(cmd, &bin)
}

#[cfg(unix)]
fn run(mut cmd: Command, bin: &Path) -> ExitCode {
    use std::os::unix::process::CommandExt;
    let err = cmd.exec();
    eprintln!("caster: cannot run {}: {err}", bin.display());
    ExitCode::from(1)
}

#[cfg(not(unix))]
fn run(mut cmd: Command, bin: &Path) -> ExitCode {
    match cmd.status() {
        Ok(status) => ExitCode::from(status.code().map_or(1, |c| u8::try_from(c).unwrap_or(1))),
        Err(err) => {
            eprintln!("caster: cannot run {}: {err}", bin.display());
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cockpit_is_found_beside_the_executable_before_path() {
        let tmp = tempfile::tempdir().unwrap();
        let beside = tmp.path().join("bin");
        let on_path = tmp.path().join("path");
        std::fs::create_dir_all(&beside).unwrap();
        std::fs::create_dir_all(&on_path).unwrap();
        let exe = beside.join(format!("caster{}", std::env::consts::EXE_SUFFIX));
        let path = std::env::join_paths([on_path.clone()]).unwrap();

        assert_eq!(find_cockpit(Some(&exe), Some(&path)), None);
        std::fs::write(on_path.join(cockpit_file()), b"").unwrap();
        assert_eq!(
            find_cockpit(Some(&exe), Some(&path)),
            Some(on_path.join(cockpit_file()))
        );
        std::fs::write(beside.join(cockpit_file()), b"").unwrap();
        assert_eq!(find_cockpit(Some(&exe), Some(&path)), Some(beside.join(cockpit_file())));
        assert_eq!(find_cockpit(None, None), None);
    }
}
