use crate::core::Core;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

pub(super) fn icon_rect(app: &AppHandle) -> Option<tauri::Rect> {
    app.tray_by_id("main")?.rect().ok().flatten()
}

pub fn update_value(core: &mut Core, title: &str) {
    let app = &core.app;
    if let Some(tray) = app.tray_by_id("main") {
        let tip = if title.is_empty() { "MeterNest".to_owned() } else { format!("MeterNest · {title}") };
        let _ = tray.set_tooltip(Some(tip));
    }
    if title.is_empty() {
        if let Some(window) = app.get_webview_window("tray-value") {
            let _ = window.hide();
        }
        return;
    }
    if app.get_webview_window("tray-value").is_none() {
        let body = serde_json::to_string(title).unwrap_or_default();
        let result = WebviewWindowBuilder::new(app, "tray-value", WebviewUrl::App("codex-monitor/tray-value.html".into()))
            .initialization_script(format!("window.initialTrayValue = {body};"))
            .title("MeterNest")
            .inner_size(100.0, 26.0)
            .decorations(false)
            .resizable(false)
            .skip_taskbar(true)
            .focusable(false)
            .always_on_top(true)
            .shadow(false)
            .visible(false)
            .build();
        if result.is_err() {
            return;
        }
        schedule_reposition(core);
    }
    if let Some(window) = app.get_webview_window("tray-value") {
        let body = serde_json::to_string(title).unwrap_or_default();
        let _ = window.eval(format!("window.initialTrayValue = {body}; window.renderTrayValue?.();"));
        reposition(&window, title);
    }
}

fn schedule_reposition(core: &Core) {
    core.handle.post_after(1400, Box::new(|core| {
        if core.monitor.disposed {
            return;
        }
        let Some(window) = core.app.get_webview_window("tray-value") else { return };
        let value = crate::monitor::tray_title::tray_value_title(&core.monitor.state, &core.prefs());
        if !value.is_empty() {
            reposition(&window, &value);
        }
        schedule_reposition(core);
    }));
}

fn reposition(window: &tauri::WebviewWindow, value: &str) {
    let Some(rect) = icon_rect(window.app_handle()) else {
        let _ = window.hide();
        return;
    };
    let pos = rect.position.to_physical::<f64>(1.0);
    let size = rect.size.to_physical::<f64>(1.0);
    let center = PhysicalPosition::new(pos.x + size.width / 2.0, pos.y + size.height / 2.0);
    let Ok(Some(monitor)) = window.app_handle().monitor_from_point(center.x, center.y) else {
        let _ = window.hide();
        return;
    };
    let work = monitor.work_area();
    let right = work.position.x + work.size.width as i32;
    let bottom = work.position.y + work.size.height as i32;
    let scale = monitor.scale_factor();
    let width = ((value.chars().count() as f64 * 8.0 + 34.0) * scale).round() as i32;
    let height = (26.0 * scale).round() as i32;
    let gap = (4.0 * scale).round() as i32;
    // Keep the readout inside the work area, including when Explorer moves the taskbar.
    let x = (center.x.round() as i32 - width / 2).clamp(work.position.x, (right - width).max(work.position.x));
    let y = if center.y >= bottom as f64 {
        bottom - height - gap
    } else if center.y < work.position.y as f64 {
        work.position.y + gap
    } else if center.x < work.position.x as f64 || center.x >= right as f64 {
        (center.y.round() as i32 - height / 2).clamp(work.position.y, (bottom - height).max(work.position.y))
    } else {
        // The tray icon is in Explorer's overflow menu, or the taskbar is hidden.
        let _ = window.hide();
        return;
    };
    let position = PhysicalPosition::new(x, y);
    let size = PhysicalSize::new(width as u32, height as u32);
    if window.outer_position().ok() != Some(position) {
        let _ = window.set_position(position);
    }
    if window.inner_size().ok() != Some(size) {
        let _ = window.set_size(size);
    }
    if !window.is_visible().unwrap_or(false) {
        let _ = window.show();
    }
}
