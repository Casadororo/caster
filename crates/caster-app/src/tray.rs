//! The tray icon, its menu and the Windows taskbar overlay (docs/design/app.md §2.9).
//! Window creation is always delegated to [`crate::window::open_main`], never performed in these handlers.

use crate::state::AppCore;
use std::sync::Arc;
use tauri::image::Image;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Runtime};

const TRAY: &str = "main";

/// The count shown on the icon: 1 to 9, then 9+.
pub fn count_text(count: u32) -> String {
    match count {
        0 => String::new(),
        1..=9 => count.to_string(),
        _ => "9+".into(),
    }
}

fn clip_tooltip(text: &str) -> String {
    const MAX_CHARS: usize = 127;
    if text.chars().count() <= MAX_CHARS {
        return text.into();
    }
    let mut clipped = text.chars().take(MAX_CHARS - 1).collect::<String>();
    clipped.push('…');
    clipped
}

/// The tray tooltip, including each project's count, clipped to Windows' 127-character limit.
pub fn tooltip(core: &AppCore) -> String {
    let view = core.projects_view();
    let total: u32 = view.projects.iter().map(|p| p.badges.needs_you).sum();
    let projects = view
        .projects
        .iter()
        .map(|p| format!("{} {}", p.name, p.badges.needs_you))
        .collect::<Vec<_>>()
        .join(", ");
    let text = if projects.is_empty() {
        format!("caster: {total} need you")
    } else {
        format!("caster: {total} need you ({projects})")
    };
    clip_tooltip(&text)
}

fn menu<R: Runtime>(app: &AppHandle<R>, core: &Arc<AppCore>) -> tauri::Result<Menu<R>> {
    let mut b = MenuBuilder::new(app);
    for p in &core.projects_view().projects {
        let item = MenuItemBuilder::with_id(
            format!("project:{}", p.id),
            format!("{} ({})", p.name, p.badges.needs_you),
        )
        .build(app)?;
        b = b.item(&item);
    }
    let open = MenuItemBuilder::with_id("open", "Open").build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "Quit").build(app)?;
    b.item(&open).item(&quit).build()
}

/// Builds the tray. Its callbacks only focus state, quit, or schedule window creation.
pub fn build<R: Runtime>(app: &AppHandle<R>, core: &Arc<AppCore>) -> tauri::Result<()> {
    let for_menu = core.clone();
    let for_click = core.clone();
    TrayIconBuilder::with_id(TRAY)
        .icon(icon(0))
        .icon_as_template(false)
        .tooltip(tooltip(core))
        .menu(&menu(app, core)?)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| {
            let id = event.id().as_ref();
            match id {
                "open" => crate::window::open_main(app, &for_menu),
                "quit" => app.exit(0),
                _ => {
                    if let Some(project) = id.strip_prefix("project:") {
                        let _ = crate::reads::focus_project(&for_menu, project);
                        let _ = app.emit_to(crate::window::MAIN, "projects:changed", for_menu.projects_view());
                        crate::window::open_main(app, &for_menu);
                    }
                }
            }
        })
        .on_tray_icon_event(move |app, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                crate::window::open_main(app.app_handle(), &for_click);
            }
        })
        .build(app)?;
    update(app, core);
    Ok(())
}

/// Updates the icon, tooltip, project menu and taskbar overlay after a round.
pub fn update<R: Runtime>(app: &AppHandle<R>, core: &Arc<AppCore>) {
    let total = core.projects_view().projects.iter().map(|p| p.badges.needs_you).sum();
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_icon(Some(icon(total)));
        let _ = tray.set_tooltip(Some(tooltip(core)));
        if let Ok(menu) = menu(app, core) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    if let Some(window) = app.get_webview_window(crate::window::MAIN) {
        update_window(&window, total);
    }
}

/// Sets the Windows overlay to the same count as the tray icon.
pub fn update_window<R: Runtime>(window: &tauri::WebviewWindow<R>, count: u32) {
    #[cfg(windows)]
    let _ = window.set_overlay_icon(Some(icon(count)));
    #[cfg(not(windows))]
    let _ = (window, count);
}

fn icon(count: u32) -> Image<'static> {
    let base = Image::from_bytes(include_bytes!("../icons/32x32.png")).expect("the built-in tray icon is a PNG");
    let mut rgba = base.rgba().to_vec();
    let (width, height) = (base.width(), base.height());
    if count > 0 {
        draw_badge(&mut rgba, width, height, &count_text(count));
    }
    Image::new_owned(rgba, width, height)
}

fn draw_badge(rgba: &mut [u8], width: u32, height: u32, text: &str) {
    let scale = 2;
    let glyph_width = 3 * scale;
    let badge_width = (text.len() as u32 * (glyph_width + scale) + scale).min(width);
    let badge_height = 5 * scale + 4;
    let x0 = width.saturating_sub(badge_width);
    let y0 = height.saturating_sub(badge_height);
    for y in y0..height {
        for x in x0..width {
            pixel(rgba, width, x, y, [24, 20, 12, 240]);
        }
    }
    let mut pen = width.saturating_sub(text.len() as u32 * (glyph_width + scale));
    for ch in text.chars() {
        let glyph = match ch {
            '0'..='9' => DIGITS[ch as usize - '0' as usize],
            _ => PLUS,
        };
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..3 {
                if bits & (1 << (2 - col)) == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let x = pen + col * scale + dx;
                        let y = y0 + 2 + row as u32 * scale + dy;
                        if x < width && y < height {
                            pixel(rgba, width, x, y, [240, 181, 74, 255]);
                        }
                    }
                }
            }
        }
        pen += glyph_width + scale;
    }
}

fn pixel(rgba: &mut [u8], width: u32, x: u32, y: u32, colour: [u8; 4]) {
    let at = ((y * width + x) * 4) as usize;
    rgba[at..at + 4].copy_from_slice(&colour);
}

const PLUS: [u8; 5] = [0b000, 0b010, 0b111, 0b010, 0b000];
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_count_uses_bitmap_digits_then_nine_plus() {
        assert_eq!(count_text(0), "");
        assert_eq!(count_text(1), "1");
        assert_eq!(count_text(9), "9");
        assert_eq!(count_text(10), "9+");
        let plain = icon(0);
        let counted = icon(12);
        assert_ne!(plain.rgba(), counted.rgba());
    }

    #[test]
    fn tray_tooltip_clips_to_127_characters_with_an_ellipsis() {
        let longest = "é".repeat(127);
        assert_eq!(clip_tooltip(&longest), longest);
        let clipped = clip_tooltip(&"é".repeat(128));
        assert_eq!(clipped.chars().count(), 127);
        assert!(clipped.ends_with('…'));
    }
}
