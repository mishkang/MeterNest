mod taskbar_layout;
mod taskbar_render;
mod tray;
mod tray_percentage;

use crate::desktop::{AppHandle, LogicalSize, PhysicalPosition, PhysicalSize, WebviewWindow};
use std::ptr::null;
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::{
    HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
    Shell::ShellExecuteW,
    WindowsAndMessaging::{
        GetCursorPos, MessageBoxW, IDOK, MB_ICONERROR, MB_OK, MB_OKCANCEL, SW_SHOWNORMAL,
    },
};

pub(crate) use tray::Readout;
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
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(url).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        ) as isize
            > 32
    }
}

pub fn config_failure_dialog(error: &crate::error::AppError) {
    show_startup_error(
        "无法读取 MeterNest 的配置。请检查 %LOCALAPPDATA%\\MeterNest 的权限。",
        error,
    );
}

pub fn startup_failure_dialog(error: &crate::error::AppError) {
    show_startup_error("无法启动 MeterNest。", error);
}

fn show_startup_error(key: &str, error: &dyn std::fmt::Display) {
    let language = crate::i18n::resolve(&serde_json::Value::Null);
    let message = crate::i18n::text(language, key);
    let message = format!(
        "{message}\n\n{}",
        crate::i18n::text(language, &error.to_string())
    );
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(&message).as_ptr(),
            wide("MeterNest").as_ptr(),
            MB_OK | MB_ICONERROR,
        )
    };
}

pub fn failure_dialog(language: &str) -> i32 {
    let message = crate::i18n::text(language, "无法创建系统托盘图标。点击确定打开设置。");
    let choice = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(message).as_ptr(),
            wide("MeterNest").as_ptr(),
            MB_OKCANCEL | MB_ICONERROR,
        )
    };
    i32::from(choice != IDOK)
}

fn work_area(monitor: HMONITOR) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    (unsafe { GetMonitorInfoW(monitor, &mut info) } != 0).then_some(info.rcWork)
}

pub fn fit_settings(window: &WebviewWindow, height: f64) {
    let Ok(hwnd) = window.hwnd() else { return };
    let monitor = unsafe { MonitorFromWindow(hwnd as _, MONITOR_DEFAULTTONEAREST) };
    let Some(work) = work_area(monitor) else {
        return;
    };
    let Ok(scale) = window.scale_factor() else {
        return;
    };
    let frame_height = window
        .outer_size()
        .ok()
        .zip(window.inner_size().ok())
        .map_or(0, |(outer, inner)| {
            outer.height.saturating_sub(inner.height)
        }) as i32;
    let height = height.min((work.bottom - work.top - frame_height).max(1) as f64 / scale);
    let _ = window.set_size(LogicalSize::new(700.0, height));
    if let (Ok(position), Ok(outer_width)) = (window.outer_position(), window.outer_size().map(|size| size.width as i32)) {
        let outer_height = (height * scale).round() as i32 + frame_height;
        let max_x = (work.right - outer_width).max(work.left);
        let max_y = (work.bottom - outer_height).max(work.top);
        let (x, y) = if window.has_saved_settings_position().unwrap_or(false) {
            (position.x.clamp(work.left, max_x), position.y.clamp(work.top, max_y))
        } else {
            (work.left + (max_x - work.left) / 2, work.top + (max_y - work.top) / 2)
        };
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
}

pub fn position_panel(app: &AppHandle, height: f64) {
    let Some(panel) = app.get_webview_window("panel") else {
        return;
    };
    let anchor = tray::readout_rect(app).or_else(|| tray::icon_rect(app));
    let point = anchor
        .map(|rect| POINT {
            x: (rect.position.x + f64::from(rect.size.width) / 2.0).round() as i32,
            y: (rect.position.y + f64::from(rect.size.height) / 2.0).round() as i32,
        })
        .or_else(|| {
            let mut position = POINT::default();
            (unsafe { GetCursorPos(&mut position) } != 0).then_some(position)
        });
    let monitor = unsafe { MonitorFromPoint(point.unwrap_or_default(), MONITOR_DEFAULTTONEAREST) };
    let Some(work) = work_area(monitor) else {
        return;
    };
    let (mut x_dpi, mut y_dpi) = (96, 96);
    let result = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x_dpi, &mut y_dpi) };
    let scale = if result >= 0 {
        f64::from(x_dpi) / 96.0
    } else {
        panel.scale_factor().unwrap_or(1.0)
    };
    let width = (408.0 * scale)
        .round()
        .min(f64::from(work.right - work.left)) as i32;
    let height = ((height + 32.0) * scale)
        .round()
        .min(f64::from(work.bottom - work.top)) as i32;
    let x = point
        .map_or(work.right - width, |point| point.x - width / 2)
        .clamp(work.left, work.right - width);
    let y = anchor
        .map_or(work.bottom - height, |rect| {
            let top = rect.position.y.round() as i32;
            let below = top + rect.size.height as i32;
            if below + height <= work.bottom {
                below
            } else {
                top - height
            }
        })
        .clamp(work.top, work.bottom - height);
    let _ = panel.set_position(PhysicalPosition::new(x, y));
    let _ = panel.set_size(PhysicalSize::new(width as u32, height as u32));
}

pub fn register_shortcut(path: &str) -> windows::core::Result<()> {
    use std::mem::ManuallyDrop;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::{
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::{
            Com::StructuredStorage::{
                PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
            },
            Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            Variant::VT_LPWSTR,
        },
        UI::Shell::PropertiesSystem::{
            IPropertyStore, SHGetPropertyStoreFromParsingName, GPS_READWRITE,
        },
    };
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let shortcut = wide(path);
    let mut app_id = wide(crate::constants::APP_ID);
    let value = PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_LPWSTR,
                Anonymous: PROPVARIANT_0_0_0 {
                    pwszVal: PWSTR(app_id.as_mut_ptr()),
                },
                ..Default::default()
            }),
        },
    };
    let result = unsafe {
        (|| {
            let store: IPropertyStore =
                SHGetPropertyStoreFromParsingName(PCWSTR(shortcut.as_ptr()), None, GPS_READWRITE)?;
            store.SetValue(&PKEY_AppUserModel_ID, &value)?;
            store.Commit()
        })()
    };
    unsafe { CoUninitialize() };
    result
}
