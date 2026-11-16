//! The app data dir and its override (docs/design/app.md §3.11).
//!
//! Every file the app writes for itself (settings, window geometry, the error log, the WebView2 profile) lives
//! under one root, [`AppPaths::root`]: `--data-dir <dir>` when given, else `CASTER_APP_DATA` when set, else
//! `<data_local_dir>/caster/app`. `<data_local_dir>` comes from the `dirs` crate, which on Windows asks the
//! known-folder API and ignores `LOCALAPPDATA`, so the override is the only way to move these files. Nothing else in
//! the app calls `dirs`, Tauri's path resolver or `app_data_dir()`.
//!
//! The one write of D1a outside this root is not the app's own file: the quota tick runs the registry op `quota`,
//! which keeps caster's shared quota cache where the CLI and the cockpit read it (§3.11).

use caster_contracts::{CasterError, ErrorCode};
use caster_op::EnvFacts;
use std::path::{Path, PathBuf};

/// The variable that moves the app data dir when `--data-dir` is not given.
pub const DATA_ENV: &str = "CASTER_APP_DATA";

/// Where the app data dir came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataSource {
    /// `--data-dir`.
    Flag,
    /// `CASTER_APP_DATA`.
    Env,
    /// `<data_local_dir>/caster/app`.
    Default,
}

/// The app's own files, all under [`AppPaths::root`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub root: PathBuf,
    pub source: DataSource,
}

impl AppPaths {
    /// The data dir from the flag, the environment or the default, made absolute against `cwd`.
    pub fn resolve(flag: Option<&Path>, env: &EnvFacts, cwd: &Path) -> Result<Self, CasterError> {
        let absolute = |p: PathBuf| if p.is_absolute() { p } else { cwd.join(p) };
        if let Some(dir) = flag.filter(|d| !d.as_os_str().is_empty()) {
            return Ok(Self {
                root: absolute(dir.to_path_buf()),
                source: DataSource::Flag,
            });
        }
        if let Some(dir) = env.get(DATA_ENV).map(str::trim).filter(|v| !v.is_empty()) {
            return Ok(Self {
                root: absolute(PathBuf::from(dir)),
                source: DataSource::Env,
            });
        }
        let base = dirs::data_local_dir().ok_or_else(|| {
            CasterError::new(
                ErrorCode::Io,
                "no local data directory on this system; pass --data-dir or set CASTER_APP_DATA",
            )
        })?;
        Ok(Self {
            root: base.join("caster").join("app"),
            source: DataSource::Default,
        })
    }

    /// A root given directly (tests).
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            source: DataSource::Flag,
        }
    }

    /// `settings.json`: theme, notifications, close to tray, drafts.
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    /// `window.json`: geometry, maximised, the last project.
    pub fn window(&self) -> PathBuf {
        self.root.join("window.json")
    }

    /// The WebView2 user data folder (`WebviewWindowBuilder::data_directory`).
    pub fn webview2(&self) -> PathBuf {
        self.root.join("webview2")
    }

    /// `app.log`: errors only.
    pub fn log(&self) -> PathBuf {
        self.root.join("app.log")
    }

    /// Every file and dir the app may write, for tests and the smoke's written-file check.
    pub fn all(&self) -> Vec<PathBuf> {
        vec![self.settings(), self.window(), self.webview2(), self.log()]
    }
}

/// Every file this process wrote through [`write_atomic`] or [`note_written`], for the smoke report (§6.4).
static WRITTEN: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Records a file the app wrote.
pub fn note_written(path: &Path) {
    let mut w = WRITTEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !w.iter().any(|p| p == path) {
        w.push(path.to_path_buf());
    }
}

/// Every file the app wrote so far, in the order of the first write.
pub fn written() -> Vec<PathBuf> {
    WRITTEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Writes `bytes` to `path` through a temporary file in the same dir and a rename, creating the dir.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), CasterError> {
    note_written(path);
    let io = |what: &str, e: std::io::Error| {
        CasterError::new(ErrorCode::Io, format!("cannot {what} {}: {}", path.display(), e.kind()))
    };
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| io("create the dir of", e))?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| io("write", e))?;
    std::fs::rename(&tmp, path).map_err(|e| io("replace", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn env(pairs: &[(&str, &str)]) -> EnvFacts {
        let vars: BTreeMap<String, String> = pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect();
        EnvFacts::from_vars(vars, false, false)
    }

    #[test]
    fn app_paths_prefer_the_flag_then_the_variable() {
        let cwd = std::env::temp_dir();
        let flag = cwd.join("flag-dir");
        let p = AppPaths::resolve(Some(&flag), &env(&[(DATA_ENV, "elsewhere")]), &cwd).unwrap();
        assert_eq!((p.root.as_path(), p.source), (flag.as_path(), DataSource::Flag));

        let p = AppPaths::resolve(None, &env(&[(DATA_ENV, "rel")]), &cwd).unwrap();
        assert_eq!((p.root, p.source), (cwd.join("rel"), DataSource::Env));

        let p = AppPaths::resolve(Some(Path::new("data")), &env(&[]), &cwd).unwrap();
        assert_eq!(p.root, cwd.join("data"), "a relative flag is made absolute");

        let p = AppPaths::resolve(None, &env(&[(DATA_ENV, "  ")]), &cwd).unwrap();
        assert_eq!(p.source, DataSource::Default, "a blank variable is not set");
        assert!(p.root.ends_with(Path::new("caster").join("app")));
    }
}
