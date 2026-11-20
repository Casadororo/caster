//! `window.json` (docs/design/app.md §3.11): the project view's position, size and maximised state, and the last
//! open project. The launcher has a fixed compact size, centred, and saves nothing (§11.1). The app saves it itself rather than through the window-state plugin, which writes under the Tauri
//! identifier's config dir; this keeps every file under [`AppPaths::root`].

use crate::paths::{AppPaths, write_atomic};
use caster_contracts::CasterError;
use serde::{Deserialize, Serialize};

/// The smallest project window (§2.1).
pub const MIN_SIZE: (f64, f64) = (960.0, 600.0);
/// The first project window's size, a designed size (§2.1).
pub const DEFAULT_SIZE: (f64, f64) = (1280.0, 800.0);
/// The launcher's size, centred (§11.1).
pub const LAUNCHER_SIZE: (f64, f64) = (900.0, 600.0);
/// The smallest launcher (§11.1).
pub const LAUNCHER_MIN: (f64, f64) = (760.0, 520.0);

/// The saved window state, in logical pixels.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Geometry {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub maximized: bool,
    /// The project focused when the window last closed.
    pub project: Option<String>,
    /// Whether the one-time close-to-tray note was already shown.
    pub tray_note_seen: bool,
}

impl Geometry {
    /// The size to open with: the saved one, never below [`MIN_SIZE`], else [`DEFAULT_SIZE`].
    pub fn size(&self) -> (f64, f64) {
        match (self.width, self.height) {
            (Some(w), Some(h)) if w.is_finite() && h.is_finite() => (w.max(MIN_SIZE.0), h.max(MIN_SIZE.1)),
            _ => DEFAULT_SIZE,
        }
    }

    /// The saved position, when it is a finite point.
    pub fn position(&self) -> Option<(f64, f64)> {
        match (self.x, self.y) {
            (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Some((x, y)),
            _ => None,
        }
    }
}

/// The saved geometry; the default when the file is missing or unreadable.
pub fn load(paths: &AppPaths) -> Geometry {
    std::fs::read(paths.window())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Writes the geometry.
pub fn save(paths: &AppPaths, g: &Geometry) -> Result<(), CasterError> {
    let mut text = serde_json::to_string_pretty(g).unwrap_or_default();
    text.push('\n');
    write_atomic(&paths.window(), text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_keeps_the_minimum_size() {
        let mut g = Geometry::default();
        assert_eq!(g.size(), DEFAULT_SIZE);
        g.width = Some(400.0);
        g.height = Some(2000.0);
        assert_eq!(g.size(), (MIN_SIZE.0, 2000.0));
        g.x = Some(f64::NAN);
        g.y = Some(3.0);
        assert_eq!(g.position(), None);

        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::at(dir.path());
        g.x = Some(10.0);
        g.project = Some("demo".into());
        save(&paths, &g).unwrap();
        assert_eq!(load(&paths), g);
    }
}
