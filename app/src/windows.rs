use crate::core::Core;
use crate::desktop::{AppHandle, View, WebviewWindow};
#[cfg(target_os = "macos")]
use crate::macos;

#[cfg(target_os = "macos")]
const PANEL_WIDTH: f64 = 344.0;
#[cfg(target_os = "windows")]
const PANEL_WIDTH: f64 = 360.0;
pub const PANEL_HEIGHT: f64 = 530.0;
// Transparent space for the CSS shadow. Keep in sync with panel.css.
const PANEL_SHADOW_SIDE: f64 = 24.0;
const PANEL_SHADOW_BOTTOM: f64 = 32.0;

#[cfg(target_os = "macos")]
pub fn position_panel(
    anchor: (f64, f64, f64, f64),
    area: macos::ScreenFrame,
    max_height: f64,
) -> (f64, f64, f64, f64) {
    // Fit the visible panel in the work area and its shadow on the display.
    let left = area.x.max(area.frame_x + PANEL_SHADOW_SIDE);
    let right = (area.x + area.width).min(area.frame_x + area.frame_width - PANEL_SHADOW_SIDE);
    let top = area.y.max(area.frame_y);
    let bottom = (area.y + area.height).min(area.frame_y + area.frame_height - PANEL_SHADOW_BOTTOM);
    let width = PANEL_WIDTH.min(right - left);
    let height = max_height.min(bottom - top);
    let x = (anchor.0 + anchor.2 / 2.0 - width / 2.0)
        .round()
        .clamp(left, right - width);
    // The transparent padding receives mouse events too. Keep it off the tray.
    let below = (anchor.1 + anchor.3).max(area.y);
    let preferred = if below + height <= bottom {
        below
    } else {
        anchor.1 - PANEL_SHADOW_BOTTOM - height
    };
    let y = preferred.clamp(top, bottom - height);
    (
        x - PANEL_SHADOW_SIDE,
        y,
        width + 2.0 * PANEL_SHADOW_SIDE,
        height + PANEL_SHADOW_BOTTOM,
    )
}

/// hover.js positioning: tooltip kept in the work area near the anchor.
#[cfg(target_os = "macos")]
pub fn position_hover(
    anchor: (f64, f64, f64, f64),
    area: macos::ScreenFrame,
    width: f64,
    height: f64,
) -> (f64, f64) {
    let width = width.min(area.width - 12.0);
    let x = (area.x + 6.0).max(
        ((anchor.0 + anchor.2 / 2.0 - width / 2.0).round()).min(area.x + area.width - width - 6.0),
    );
    // The HTML adds 4px of transparent shadow space; keep the visible edge
    // about 6px below the menu bar including that space.
    let gap = 2.0;
    let below = anchor.1 + anchor.3 + gap;
    let y = (area.y + gap).max(
        if below + height <= area.y + area.height - gap {
            below
        } else {
            anchor.1 - height - gap
        }
        .min(area.y + area.height - height - gap),
    );
    (x, y)
}

pub fn ensure_panel_window(core: &mut Core) -> bool {
    if core.monitor.panel_created {
        return true;
    }
    let window = core.app.create_window(
        View::Panel,
        crate::i18n::text(crate::i18n::resolve(&core.prefs()), "额度速览").into(),
        crate::i18n::initialization_script(core),
        PANEL_WIDTH + 2.0 * PANEL_SHADOW_SIDE,
        PANEL_HEIGHT + PANEL_SHADOW_BOTTOM,
    );
    let Ok(window) = window else {
        if let Err(error) = window {
            eprintln!("MeterNest: {error}");
        }
        return false;
    };
    #[cfg(target_os = "macos")]
    if !macos::panel::attach(&window) {
        let _ = window.destroy();
        return false;
    }
    #[cfg(target_os = "windows")]
    let _ = window;
    core.monitor.panel_created = true;
    core.monitor.panel_loaded = false;
    true
}

pub fn ensure_settings_window(core: &mut Core) {
    let page = core.settings.selected_page.clone();
    if let Some(window) = core.app.get_webview_window("settings") {
        if core.settings.loaded {
            let _ = window.emit("meternest-settings-navigate", &page);
        } else {
            core.settings.pending_navigate = Some(page);
        }
        if window.is_visible().unwrap_or(false) {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
        return;
    }
    let title = format!(
        "MeterNest · {}",
        crate::i18n::text(crate::i18n::resolve(&core.prefs()), "设置")
    );
    match core.app.create_window(
        View::Settings,
        title,
        crate::i18n::initialization_script(core),
        700.0,
        700.0,
    ) {
        Ok(window) => {
            core.settings.created = true;
            core.settings.loaded = false;
            core.settings.pending_navigate = Some(page);
            // Normally the WebView reveals the window after rendering and sizing.
            core.handle.post_after(4000, Box::new(move |_| {
                let _ = window.reveal_settings();
            }));
        }
        Err(error) => crate::startup_failure_dialog(&error),
    }
}

#[cfg(target_os = "macos")]
pub fn ensure_hover_window(core: &mut Core) -> bool {
    if core.monitor.hover.created {
        return true;
    }
    let title =
        crate::i18n::text(crate::i18n::resolve(&core.prefs()), "MeterNest 额度提示").to_owned();
    let Ok(window) = core.app.create_window(
        View::Hover,
        title,
        crate::i18n::initialization_script(core),
        160.0,
        42.0,
    ) else {
        return false;
    };
    macos::configure_hover_window(&window);
    let _ = window.set_ignore_cursor_events(true);
    core.monitor.hover.created = true;
    core.monitor.hover.loaded = false;
    true
}

pub fn loaded(window: &WebviewWindow) {
    let Some(state) = window.app_handle().core() else {
        return;
    };
    match window.label() {
        "panel" => state.post_job(Box::new(|core| {
            core.monitor.panel_loaded = true;
            crate::monitor::publish(core);
        })),
        "settings" => state.post_job(Box::new(|core| {
            core.settings.loaded = true;
            let page = core
                .settings
                .pending_navigate
                .take()
                .unwrap_or_else(|| core.settings.selected_page.clone());
            if let Some(window) = core.app.get_webview_window("settings") {
                let _ = window.emit("meternest-settings-navigate", &page);
            }
        })),
        _ => {}
    }
}

pub fn closed(app: &AppHandle, view: View) {
    if view != View::Settings {
        return;
    }
    if let Some(state) = app.core() {
        state.post_job(Box::new(|core| {
            core.settings.created = false;
            core.settings.loaded = false;
            core.settings.pending_navigate = None;
            if !core.ready {
                core.app.exit(0);
            }
        }));
    }
}

pub fn focused(app: &AppHandle, view: View, focused: bool) {
    let Some(state) = app.core() else {
        return;
    };
    if view == View::Settings && focused {
        state.post_job(Box::new(|core| {
            if core.monitor.panel_visible
                && core
                    .app
                    .get_webview_window("settings")
                    .is_some_and(|window| window.is_focused().unwrap_or(false))
            {
                crate::monitor::hide_panel(core);
            }
        }));
    }
    #[cfg(target_os = "windows")]
    if view == View::Panel && !focused {
        state.post_after(
            75,
            Box::new(|core| {
                if core
                    .app
                    .get_webview_window("panel")
                    .is_some_and(|window| !window.is_focused().unwrap_or(false))
                {
                    crate::monitor::hide_panel(core);
                }
            }),
        );
    }
}

#[cfg(target_os = "macos")]
pub fn set_hover_bounds(window: &WebviewWindow, x: f64, y: f64, width: f64, height: f64) {
    use crate::desktop::{LogicalPosition, LogicalSize};
    let _ = window.set_size(LogicalSize::new(width, height));
    let _ = window.set_position(LogicalPosition::new(x, y));
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn panel_shadow_stays_below_the_menu_bar() {
        let area = macos::ScreenFrame {
            x: 0.0,
            y: 30.0,
            width: 1440.0,
            height: 820.0,
            frame_x: 0.0,
            frame_y: 0.0,
            frame_width: 1440.0,
            frame_height: 900.0,
        };
        let anchor = (700.0, 0.0, 42.0, 30.0);
        for height in [370.0, 744.0] {
            let (_, y, _, _) = position_panel(anchor, area, height);
            assert_eq!(y, anchor.1 + anchor.3);
        }
    }
}
