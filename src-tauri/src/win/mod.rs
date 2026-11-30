mod tray;
mod taskbar_layout;
mod taskbar_render;

use std::ptr::null;
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::UI::{
    Shell::ShellExecuteW,
    WindowsAndMessaging::{MessageBoxW, IDOK, MB_ICONERROR, MB_OK, MB_OKCANCEL, SW_SHOWNORMAL},
};

pub use tray::{dispose_readout, start_readout, update_value};

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

pub fn preferred_language() -> Option<String> {
    let id = unsafe { GetUserDefaultUILanguage() };
    let tag = match id & 0x03ff {
        0x04 if matches!(id, 0x0404 | 0x0c04 | 0x1404) => "zh-Hant",
        0x04 => "zh-Hans",
        0x09 => "en",
        0x0c => "fr",
        0x11 => "ja",
        0x12 => "ko",
        _ => return None,
    };
    Some(tag.to_owned())
}

pub fn open_url(url: &str) -> bool {
    if !url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https")) {
        return false;
    }
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(), wide("open").as_ptr(), wide(url).as_ptr(),
            null(), null(), SW_SHOWNORMAL,
        ) as isize > 32
    }
}

pub fn config_failure_dialog(error: &crate::error::AppError) {
    show_startup_error("无法读取 MeterNest 的配置。请检查 %LOCALAPPDATA%\\MeterNest 的权限。", error);
}

pub fn startup_failure_dialog(error: &tauri::Error) {
    show_startup_error("无法启动 MeterNest。", error);
}

fn show_startup_error(key: &str, error: &dyn std::fmt::Display) {
    let language = crate::i18n::resolve(&serde_json::Value::Null);
    let message = crate::i18n::text(language, key);
    let message = format!("{message}\n\n{}", crate::i18n::text(language, &error.to_string()));
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(&message).as_ptr(), wide("MeterNest").as_ptr(), MB_OK | MB_ICONERROR) };
}

pub fn failure_dialog(language: &str) -> i32 {
    let message = crate::i18n::text(language, "无法创建系统托盘图标。点击确定打开设置。");
    let choice = unsafe {
        MessageBoxW(std::ptr::null_mut(), wide(message).as_ptr(), wide("MeterNest").as_ptr(), MB_OKCANCEL | MB_ICONERROR)
    };
    i32::from(choice != IDOK)
}

pub fn fit_settings(window: &WebviewWindow, height: f64) {
    let Ok(Some(monitor)) = window.current_monitor() else { return };
    let work = monitor.work_area();
    let scale = monitor.scale_factor();
    let frame_height = window.outer_size().ok().zip(window.inner_size().ok())
        .map_or(0, |(outer, inner)| outer.height.saturating_sub(inner.height));
    let height = height.min(work.size.height.saturating_sub(frame_height) as f64 / scale);
    let _ = window.set_size(LogicalSize::new(700.0, height));
    if let Ok(position) = window.outer_position() {
        let bottom = work.position.y + work.size.height as i32;
        let y = position.y.min(bottom - (height * scale).round() as i32 - frame_height as i32).max(work.position.y);
        let _ = window.set_position(PhysicalPosition::new(position.x, y));
    }
}

pub fn position_panel(app: &AppHandle, height: f64) {
    let Some(panel) = app.get_webview_window("panel") else { return };
    let rect = tray::readout_rect(app).or_else(|| tray::icon_rect(app));
    let anchor = rect.map(|rect| (rect.position.to_physical::<f64>(1.0), rect.size.to_physical::<f64>(1.0)));
    let point = anchor.map(|(position, size)| PhysicalPosition::new(position.x + size.width / 2.0, position.y + size.height / 2.0))
        .or_else(|| app.cursor_position().ok());
    let monitor = point.and_then(|point| app.monitor_from_point(point.x, point.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    let width = (408.0 * scale).round().min(work.size.width as f64) as u32;
    let height = ((height + 32.0) * scale).round().min(work.size.height as f64) as u32;
    let left = work.position.x;
    let top = work.position.y;
    let right = left + work.size.width as i32;
    let bottom = top + work.size.height as i32;
    let x = point.map_or(right - width as i32, |point| point.x.round() as i32 - width as i32 / 2)
        .clamp(left, right - width as i32);
    let y = anchor.map_or(bottom - height as i32, |(position, size)| {
        let below = (position.y + size.height).round() as i32;
        if below + height as i32 <= bottom { below } else { position.y.round() as i32 - height as i32 }
    }).clamp(top, bottom - height as i32);
    let _ = panel.set_position(PhysicalPosition::new(x, y));
    let _ = panel.set_size(PhysicalSize::new(width, height));
}
