//! `settings.json` (docs/design/app.md §3.4 `settings_set`, §3.11).
//!
//! The webview cannot decide what is persisted: `settings_set` takes a [`SettingsPatch`] whose keys and values are
//! checked here (unknown keys are refused when the patch is parsed), and the file holds only what Rust writes. Each
//! draft is capped and secret-linted here; a matching draft stays in memory but is left out of the disk write.

use crate::ipc::types::{Settings, SettingsPatch};
use crate::paths::{AppPaths, write_atomic};
use caster_contracts::{CasterError, ErrorCode};
use serde_json::Value;

/// The longest draft, in characters.
pub const DRAFT_MAX: usize = 8_000;
/// The largest total of all draft strings, in UTF-8 bytes.
pub const DRAFTS_MAX_BYTES: usize = 64 * 1024;

/// The settings on disk; the defaults when the file is missing or unreadable.
pub fn load(paths: &AppPaths) -> Settings {
    let mut settings = std::fs::read(paths.settings())
        .ok()
        .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
        .unwrap_or_default();
    settings.notifications = false;
    settings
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

/// Checks draft IDs and both caps before any setting is changed or written.
pub fn check_drafts(
    current: &Settings,
    patch: &SettingsPatch,
    known: impl Fn(&str) -> bool,
) -> Result<Settings, CasterError> {
    let mut s = current.clone();
    if let Some(drafts) = &patch.drafts {
        for (project, text) in drafts {
            if !known(project) {
                return Err(CasterError::new(
                    ErrorCode::Usage,
                    format!("no project {:?} in this app", short(project)),
                ));
            }
            if text.chars().count() > DRAFT_MAX {
                return Err(CasterError::new(
                    ErrorCode::Usage,
                    format!("a draft is longer than {DRAFT_MAX} characters"),
                ));
            }
        }
        for (project, text) in drafts {
            if text.is_empty() {
                s.drafts.remove(project);
            } else {
                s.drafts.insert(project.clone(), text.clone());
            }
        }
        let bytes: usize = s.drafts.values().map(String::len).sum();
        if bytes > DRAFTS_MAX_BYTES {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("the drafts together are larger than {} KB", DRAFTS_MAX_BYTES / 1024),
            ));
        }
    }
    Ok(s)
}

/// The settings with `patch` applied. Notification patches are ignored while Q-A1 is unanswered.
pub fn apply(current: &Settings, patch: &SettingsPatch) -> Settings {
    let mut s = current.clone();
    if let Some(t) = patch.theme {
        s.theme = t;
    }
    s.notifications = false;
    if let Some(c) = patch.close_to_tray {
        s.close_to_tray = c;
    }
    if let Some(enabled) = patch.devtools {
        s.devtools = enabled;
    }
    if let Some(l) = patch.owner_language {
        s.owner_language = l;
    }
    s
}

/// Writes the settings. Every draft passes the secret guard again here, immediately before the write; a matching
/// draft remains in `s` (the app's memory) but is absent from the file.
pub fn save(paths: &AppPaths, s: &Settings) -> Result<(), CasterError> {
    let mut on_disk = s.clone();
    on_disk.notifications = false;
    on_disk
        .drafts
        .retain(|_, text| caster_formats::secrets::guard(text).is_ok());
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
            json!({"drafts": {"demo": 42}}),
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
    fn app_notifications_cannot_be_enabled_before_q_a1() {
        assert!(Settings::default().close_to_tray);
        let p = parse_patch(&json!({"notifications": true})).unwrap();
        let current = Settings {
            notifications: true,
            ..Settings::default()
        };
        assert!(!apply(&current, &p).notifications);
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(dir.path());
        save(&paths, &current).unwrap();
        assert!(!load(&paths).notifications);
    }

    #[test]
    fn settings_drafts_cap_each_and_their_total() {
        let mut patch = SettingsPatch {
            drafts: Some((0..9).map(|n| (format!("p{n}"), "x".repeat(DRAFT_MAX))).collect()),
            ..SettingsPatch::default()
        };
        let e = check_drafts(&Settings::default(), &patch, |_| true).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage);
        patch
            .drafts
            .as_mut()
            .unwrap()
            .insert("p8".into(), "x".repeat(DRAFTS_MAX_BYTES - 8 * DRAFT_MAX));
        let checked = check_drafts(&Settings::default(), &patch, |_| true).unwrap();
        assert_eq!(
            checked.drafts.values().map(String::len).sum::<usize>(),
            DRAFTS_MAX_BYTES
        );
        patch
            .drafts
            .as_mut()
            .unwrap()
            .insert("p0".into(), "x".repeat(DRAFT_MAX + 1));
        assert!(check_drafts(&checked, &patch, |_| true).is_err());
        assert!(check_drafts(&checked, &patch, |id| id != "p1").is_err());
    }

    #[test]
    fn settings_round_trip_with_safe_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(dir.path());
        assert_eq!(load(&paths), Settings::default(), "missing file: defaults");
        let s = Settings {
            theme: Theme::Light,
            drafts: [("demo".to_string(), "a saved draft".to_string())].into(),
            ..Settings::default()
        };
        save(&paths, &s).unwrap();
        let text = std::fs::read_to_string(paths.settings()).unwrap();
        assert!(text.contains("a saved draft"), "{text}");
        assert_eq!(load(&paths), s);
        std::fs::write(paths.settings(), b"{not json").unwrap();
        assert_eq!(load(&paths), Settings::default(), "an unreadable file: defaults");
    }
}
