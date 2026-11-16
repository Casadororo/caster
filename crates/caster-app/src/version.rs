//! The `caster` CLI beside the app or on PATH, and its version (docs/design/app.md §4.1): a CLI of another
//! major.minor could not read the app's provenance, so the owner check fails on a skew.
//!
//! The CLI is run through caster-io's process runner (no console window, a timeout), never by the app itself.

use caster_op::EnvFacts;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// This app's version.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The `caster` binary's file name on this platform.
pub fn caster_file() -> String {
    format!("caster{}", std::env::consts::EXE_SUFFIX)
}

/// Where a `caster` binary may be: beside `exe`, then each directory of `path`, in that order.
pub fn caster_candidates(exe: Option<&Path>, path: Option<&OsStr>) -> Vec<PathBuf> {
    let file = caster_file();
    exe.and_then(Path::parent)
        .map(|d| d.join(&file))
        .into_iter()
        .chain(path.into_iter().flat_map(std::env::split_paths).map(|d| d.join(&file)))
        .collect()
}

/// The first existing `caster` binary of [`caster_candidates`].
pub fn find_caster(exe: Option<&Path>, path: Option<&OsStr>) -> Option<PathBuf> {
    caster_candidates(exe, path).into_iter().find(|p| p.is_file())
}

/// The `PATH` of the app's environment.
pub fn path_var(env: &EnvFacts) -> Option<&OsStr> {
    env.get("PATH").map(OsStr::new)
}

/// The version `caster version --json` reports, when a CLI is found and answers within 5 s.
pub fn caster_cli(env: &EnvFacts, exe: Option<&Path>) -> Option<String> {
    let bin = find_caster(exe, path_var(env))?;
    let opts = caster_io::proc::RunOpts {
        timeout: Some(Duration::from_secs(5)),
        ..Default::default()
    };
    let out = caster_io::proc::run(&bin.to_string_lossy(), &["version", "--json"], &opts).ok()?;
    if !out.success() {
        return None;
    }
    version_from_envelope(&out.stdout)
}

/// `data.version` of a `caster.version/1` envelope.
pub fn version_from_envelope(text: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    v.get("data")?
        .get("version")?
        .as_str()
        .map(str::to_string)
        .filter(|s| !s.is_empty())
}

/// `major.minor` of a version.
pub fn major_minor(v: &str) -> Option<(u64, u64)> {
    let mut it = v.trim().split(['.', '-', '+']);
    let major = it.next()?.parse().ok()?;
    let minor = it.next()?.parse().ok()?;
    Some((major, minor))
}

/// Whether the CLI's version can read what this app writes: the same major.minor. An unparsable version is a skew.
pub fn same_major_minor(app: &str, cli: &str) -> bool {
    matches!((major_minor(app), major_minor(cli)), (Some(a), Some(c)) if a == c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compares_major_minor_only() {
        assert!(same_major_minor("0.1.0", "0.1.7"));
        assert!(same_major_minor("1.2.3", "1.2.0-dev+abc"));
        assert!(!same_major_minor("0.1.0", "0.2.0"));
        assert!(!same_major_minor("0.1.0", "garbage"));
        assert_eq!(
            version_from_envelope(r#"{"contract":"caster/1","ok":true,"data":{"version":"0.1.0"}}"#),
            Some("0.1.0".into())
        );
        assert_eq!(version_from_envelope("not json"), None);
    }

    #[test]
    fn caster_is_looked_for_beside_the_app_first() {
        let tmp = tempfile::tempdir().unwrap();
        let (beside, on_path) = (tmp.path().join("bin"), tmp.path().join("path"));
        std::fs::create_dir_all(&beside).unwrap();
        std::fs::create_dir_all(&on_path).unwrap();
        let exe = beside.join("caster-app.exe");
        let path = std::env::join_paths([on_path.clone()]).unwrap();
        assert_eq!(find_caster(Some(&exe), Some(&path)), None);
        std::fs::write(on_path.join(caster_file()), b"").unwrap();
        assert_eq!(find_caster(Some(&exe), Some(&path)), Some(on_path.join(caster_file())));
        std::fs::write(beside.join(caster_file()), b"").unwrap();
        assert_eq!(find_caster(Some(&exe), Some(&path)), Some(beside.join(caster_file())));
    }
}
