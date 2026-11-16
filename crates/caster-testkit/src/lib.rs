//! caster-testkit (dev only): fixture repositories, the canary vendor server, the `fake-exec` bin and
//! `built_bin` (architecture §7.16, §17).
//!
//! - [`FixtureRepo`] builds a real git repository with a bare origin under the hermetic git environment of
//!   `caster_op::fakes::git_test_env`, with a fixed author and fixed, increasing dates, so the same builder
//!   calls always give the same SHAs.
//! - [`CanaryServer`] is a local HTTP server that records every request, for proving that a token never reaches
//!   anything but its vendor endpoint (used with the `canary-endpoint` features).
//! - [`built_bin`] finds another package's binary in the target dir, because cargo sets `CARGO_BIN_EXE_*` only
//!   for the package under test.
//!
//! Every helper panics with a precise message on failure: it is test support, and a panic is a test failure.

mod canary;
mod fixture;
pub mod worlds;

pub use canary::{CanaryServer, RecordedRequest};
pub use fixture::{FIXTURE_EPOCH, FixtureRepo, LANE_EXECUTOR, brief_text, lane_branch};

use std::path::{Path, PathBuf};

/// The variables a spawned binary needs from the test runner to start processes at all: what Windows needs to
/// run programs and find its system files, the temp dirs, and `PATH` for git and sh.
pub const SYSTEM_VARS: &[&str] = &[
    "PATH",
    "SYSTEMROOT",
    "SystemRoot",
    "WINDIR",
    "SYSTEMDRIVE",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    "TMPDIR",
];

/// The runner's values of [`SYSTEM_VARS`], for a test that spawns a built binary with `env_clear()`: nothing
/// else of the runner's environment (agent markers, credentials) passes. Only this dev-only crate reads it.
pub fn system_env() -> Vec<(&'static str, std::ffi::OsString)> {
    SYSTEM_VARS
        .iter()
        .filter_map(|k| std::env::var_os(k).map(|v| (*k, v)))
        .collect()
}

/// The package that builds each workspace binary, for the "build it first" message of [`built_bin`].
const BIN_PACKAGES: &[(&str, &str)] = &[
    ("caster", "caster"),
    ("caster-cockpit", "caster-cockpit"),
    ("caster-guard", "caster-guard"),
    ("fake-exec", "caster-testkit"),
    ("xtask", "xtask"),
];

/// The package that builds the binary `name` (the name itself when it is not a known workspace binary).
pub fn bin_package(name: &str) -> &str {
    BIN_PACKAGES
        .iter()
        .find(|(bin, _)| *bin == name)
        .map_or(name, |(_, pkg)| pkg)
}

/// A workspace binary in the target dir. Panics with "run `cargo build -p <crate> --bins` first" when it is
/// missing: cargo sets `CARGO_BIN_EXE_*` only for the package under test.
///
/// The search starts from the running test executable (`<target>/<profile>/deps/<test>`), so it finds the
/// binary of the same profile and target dir, then falls back to `CARGO_TARGET_DIR` (debug, then release).
pub fn built_bin(name: &str) -> PathBuf {
    let current = std::env::current_exe().ok();
    let target_dir = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
    match find_bin(name, current.as_deref(), target_dir.as_deref()) {
        Some(path) => path,
        None => panic!(
            "`{name}` is not built: run `cargo build -p {} --bins` first",
            bin_package(name)
        ),
    }
}

/// The candidate locations of `name`, in search order, given the running executable and a target dir.
pub fn bin_candidates(name: &str, current_exe: Option<&Path>, target_dir: Option<&Path>) -> Vec<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(exe) = current_exe
        && let Some(parent) = exe.parent()
    {
        // `<target>/<profile>/deps/<test>`: the profile dir first, then `deps` itself.
        if parent.file_name().is_some_and(|n| n == "deps")
            && let Some(profile) = parent.parent()
        {
            dirs.push(profile.to_path_buf());
        }
        dirs.push(parent.to_path_buf());
    }
    if let Some(target) = target_dir {
        let target = if target.is_absolute() {
            target.to_path_buf()
        } else {
            // A relative CARGO_TARGET_DIR is relative to the workspace root, two levels above this crate.
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(target)
        };
        dirs.push(target.join("debug"));
        dirs.push(target.join("release"));
    }
    let mut seen = Vec::new();
    for d in dirs {
        let p = d.join(&file);
        if !seen.contains(&p) {
            seen.push(p);
        }
    }
    seen
}

fn find_bin(name: &str, current_exe: Option<&Path>, target_dir: Option<&Path>) -> Option<PathBuf> {
    bin_candidates(name, current_exe, target_dir)
        .into_iter()
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_bin_candidates_start_at_the_profile_dir() {
        let exe = Path::new("t").join("debug").join("deps").join("some-test");
        let c = bin_candidates("fake-exec", Some(&exe), None);
        let file = format!("fake-exec{}", std::env::consts::EXE_SUFFIX);
        assert_eq!(c[0], Path::new("t").join("debug").join(&file));
        assert_eq!(c[1], Path::new("t").join("debug").join("deps").join(&file));
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn built_bin_candidates_add_the_target_dir_profiles() {
        let target = std::env::temp_dir().join("tk-target");
        let c = bin_candidates("caster", None, Some(&target));
        let file = format!("caster{}", std::env::consts::EXE_SUFFIX);
        assert_eq!(
            c,
            vec![target.join("debug").join(&file), target.join("release").join(&file)]
        );
    }

    #[test]
    fn built_bin_names_the_package_to_build() {
        assert_eq!(bin_package("fake-exec"), "caster-testkit");
        assert_eq!(bin_package("caster-guard"), "caster-guard");
        assert_eq!(bin_package("other"), "other");
        let err = std::panic::catch_unwind(|| built_bin("caster-no-such-binary")).unwrap_err();
        let msg = err.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(
            msg.contains("run `cargo build -p caster-no-such-binary --bins` first"),
            "{msg}"
        );
    }
}
