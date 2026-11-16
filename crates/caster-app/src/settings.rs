//! `settings.json` (docs/design/app.md §3.4 `settings_set`, §3.11).
//!
//! The webview cannot decide what is persisted: `settings_set` takes a [`SettingsPatch`] whose keys and values are
//! checked here (unknown keys are refused when the patch is parsed), and the file holds only what Rust writes. Drafts
//! (D5b) are not accepted yet, so nothing typed in the webview reaches the disk.

use crate::ipc::types::{Settings, SettingsPatch};
use crate::paths::{AppPaths, write_atomic};
use caster_contracts::{CasterError, ErrorCode};
use serde_json::Value;

/// The settings on disk; the defaults when the file is missing or unreadable.
pub fn load(paths: &AppPaths) -> Settings {
    std::fs::read(paths.settings())
        .ok()
        .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
        .map(|mut s| {
            // Drafts arrive with D5b and its secret guard; a file written by a later version keeps them on disk,
            // but this version neither shows nor rewrites them.
            s.drafts.clear();
            s
        })
        .unwrap_or_default()
}

/// Parses the webview's patch: only the known keys, each with its own type. `USAGE` names the problem.
pub fn parse_patch(v: &Value) -> Result<SettingsPatch, CasterError> {
    if !v.is_object() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "the settings patch must be an object",
        ));
    }
    serde_json::from_value::<SettingsPatch>(v.clone()).map_err(|e| {
        CasterError::new(
            ErrorCode::Usage,
            format!("invalid settings patch: {}", short(&e.to_string())),
        )
    })
}

/// The settings with `patch` applied.
pub fn apply(current: &Settings, patch: &SettingsPatch) -> Settings {
    let mut s = current.clone();
    if let Some(t) = patch.theme {
        s.theme = t;
    }
    if let Some(n) = patch.notifications {
        s.notifications = n;
    }
    if let Some(c) = patch.close_to_tray {
        s.close_to_tray = c;
    }
    s
}

/// Writes the settings, without drafts.
pub fn save(paths: &AppPaths, s: &Settings) -> Result<(), CasterError> {
    let mut on_disk = s.clone();
    on_disk.drafts.clear();
    let mut text = serde_json::to_string_pretty(&on_disk)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the settings do not serialise"))?;
    text.push('\n');
    write_atomic(&paths.settings(), text.as_bytes())
}

/// A serde message clipped to its first line and 200 characters: it may quote the input, which is the owner's own.
fn short(msg: &str) -> String {
    msg.lines().next().unwrap_or_default().chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::types::Theme;
    use serde_json::json;

    #[test]
    fn settings_patch_takes_known_keys_only() {
        let p = parse_patch(&json!({"theme": "dark", "close_to_tray": true})).unwrap();
        let s = apply(&Settings::default(), &p);
        assert_eq!((s.theme, s.close_to_tray, s.notifications), (Theme::Dark, true, false));

        for bad in [
            json!({"drafts": {"demo": "text"}}),
            json!({"theme": "neon"}),
            json!({"path": "C:/x"}),
            json!(["theme"]),
            json!({"notifications": "yes"}),
        ] {
            let e = parse_patch(&bad).unwrap_err();
            assert_eq!(e.code, ErrorCode::Usage, "{bad}");
        }
    }

    #[test]
    fn settings_round_trip_without_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(dir.path());
        assert_eq!(load(&paths), Settings::default(), "missing file: defaults");
        let s = Settings {
            theme: Theme::Light,
            drafts: [("demo".to_string(), "not persisted".to_string())].into(),
            ..Settings::default()
        };
        save(&paths, &s).unwrap();
        let text = std::fs::read_to_string(paths.settings()).unwrap();
        assert!(!text.contains("not persisted"), "{text}");
        assert_eq!(load(&paths).theme, Theme::Light);
        std::fs::write(paths.settings(), b"{not json").unwrap();
        assert_eq!(load(&paths), Settings::default(), "an unreadable file: defaults");
    }
}
