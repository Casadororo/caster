//! What must hold before the app answers the launch handshake (docs/design/app.md §3.11, §3.12, §4.1).
//!
//! `caster app` starts the app with stderr closed, and a release build has no console, so a failure to start would
//! otherwise be silent: the launcher would say the app started while it had already exited. The app therefore
//! resolves its data dir and loads the user config before it echoes the nonce; a failure goes into the echo, which
//! `caster app` prints, and into `app.log` under the data dir when that dir is known.

use crate::paths::AppPaths;
use crate::projects::{LaunchOpts, explicit_user_config};
use crate::state::append_log;
use caster_contracts::config::UserConfig;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::EnvFacts;
use std::path::PathBuf;

/// What the app knows once it can start.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub cwd: PathBuf,
    pub paths: AppPaths,
    pub user: UserConfig,
    /// The user config did not load: the app starts on the launcher with an empty config, and the launcher shows
    /// this error (§11.1). It is logged too.
    pub user_error: Option<CasterError>,
}

/// Why the app cannot start, and its data dir when that was resolved.
#[derive(Debug, Clone)]
pub struct StartFailure {
    pub error: CasterError,
    pub paths: Option<AppPaths>,
}

impl StartFailure {
    /// Writes the failure to `app.log` when the data dir is known.
    pub fn log(&self) {
        if let Some(p) = &self.paths {
            append_log(p, "start", &self.error);
        }
    }
}

/// Resolves the data dir (`--data-dir`, `CASTER_APP_DATA`, the default) and loads the user config (`--user-config`,
/// `CASTER_CONFIG`, the default location). `cwd` is `None` when the current directory could not be read.
pub fn prepare(launch: &LaunchOpts, env: &EnvFacts, cwd: Option<PathBuf>) -> Result<Prepared, Box<StartFailure>> {
    let Some(cwd) = cwd else {
        return Err(Box::new(StartFailure {
            error: CasterError::new(ErrorCode::Io, "cannot read the current directory"),
            paths: None,
        }));
    };
    let paths = AppPaths::resolve(launch.data_dir.as_deref(), env, &cwd)
        .map_err(|error| Box::new(StartFailure { error, paths: None }))?;
    let explicit = explicit_user_config(launch, env);
    match caster_core::config::load_user(explicit.as_deref()) {
        Ok((user, _)) => Ok(Prepared {
            cwd,
            paths,
            user,
            user_error: None,
        }),
        Err(error) => {
            append_log(&paths, "start", &error);
            Ok(Prepared {
                cwd,
                paths,
                user: UserConfig::default(),
                user_error: Some(error),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn app_start_failure_is_logged_under_the_data_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let bad = tmp.path().join("config.toml");
        std::fs::write(&bad, "[[[bad").unwrap();
        let launch = LaunchOpts {
            user_config: Some(bad),
            data_dir: Some(tmp.path().join("data")),
            ..LaunchOpts::default()
        };
        let env = EnvFacts::from_vars(BTreeMap::new(), false, false);
        // A user config that does not load: the app starts on an empty one, with the error kept and logged.
        let p = prepare(&launch, &env, Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(p.paths.root, tmp.path().join("data"));
        assert!(p.user.projects.is_empty());
        assert!(p.user_error.is_some());
        let log = std::fs::read_to_string(tmp.path().join("data").join("app.log")).unwrap();
        assert!(log.contains(" start ") && log.lines().count() == 1, "{log}");

        // No current directory: nothing to log under, but the failure still names the problem.
        let f = prepare(&launch, &env, None).unwrap_err();
        assert!(f.paths.is_none() && f.error.message.contains("current directory"));

        // A config that loads: the app can start.
        let good = tmp.path().join("good.toml");
        std::fs::write(&good, "schema = 1\n").unwrap();
        let launch = LaunchOpts {
            user_config: Some(good),
            ..launch
        };
        let p = prepare(&launch, &env, Some(tmp.path().to_path_buf())).unwrap();
        assert_eq!(p.paths.root, tmp.path().join("data"));
    }
}
