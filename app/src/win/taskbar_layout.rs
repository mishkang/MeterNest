use super::taskbar_render::foreground;
#[path = "taskbar_gaps.rs"]
mod gaps;
use std::ptr::null_mut;
use windows::Win32::{
    Foundation::HWND as AutomationHwnd,
    System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
    UI::Accessibility::{
        CUIAutomation8, IUIAutomation2, TreeScope_Descendants, UIA_AutomationIdPropertyId,
        UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId,
        UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_CustomControlTypeId,
        UIA_EditControlTypeId, UIA_HyperlinkControlTypeId, UIA_IsKeyboardFocusablePropertyId,
        UIA_IsOffscreenPropertyId, UIA_ProcessIdPropertyId,
        UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId, UIA_RadioButtonControlTypeId,
        UIA_SplitButtonControlTypeId, UIA_TabItemControlTypeId, UIA_TextControlTypeId,
    },
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL},
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{FindWindowExW, FindWindowW, GetWindowRect, IsWindowVisible},
        },
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Placement {
    pub taskbar: isize,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
    pub foreground: u8,
}

pub(super) fn px(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

fn visible_rect(window: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    unsafe {
        (!window.is_null() && IsWindowVisible(window) != 0 && GetWindowRect(window, &mut rect) != 0
            && rect.right > rect.left && rect.bottom > rect.top).then_some(rect)
    }
}

pub(super) fn locate(value: &str) -> Option<Placement> {
    let taskbar = unsafe { FindWindowW(w!("Shell_TrayWnd"), std::ptr::null()) };
    let bar = visible_rect(taskbar)?;
    let tray = unsafe { FindWindowExW(taskbar, null_mut(), w!("TrayNotifyWnd"), std::ptr::null()) };
    let notification = visible_rect(tray).filter(|rect| rect.left > bar.left && rect.left < bar.right);
    let dpi = unsafe { GetDpiForWindow(taskbar) }.max(96);
    if bar.right - bar.left <= bar.bottom - bar.top {
        return None;
    }

    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let monitor = unsafe { MonitorFromWindow(taskbar, MONITOR_DEFAULTTONULL) };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let anchor = notification.unwrap_or(bar);
    let top = bar.top.max(info.rcMonitor.top);
    let bottom = bar.bottom.min(info.rcMonitor.bottom);
    let height = px(28, dpi).min(bottom - top);
    // Small taskbars still fit the 18-DIP M. Auto-hidden bars expose only an edge.
    if height < px(20, dpi) {
        return None;
    }
    let center_y = anchor.top + (anchor.bottom - anchor.top) / 2;
    let y = (center_y - height / 2).clamp(top, bottom - height);
    let width = px(30 + 8 * i32::try_from(value.chars().count()).ok()?, dpi);
    let (tray_left, mut controls) = scan_row(taskbar, &bar, notification.map(|r| r.left), y, y + height)?;
    let left = bar.left.max(info.rcMonitor.left);
    // A tray-only UIA subtree cannot tell us whether the task-button area is free.
    if !controls.iter().any(|&(start, end)| start >= bar.left && end <= tray_left) {
        return None;
    }
    let x = gaps::nearest_slot(left, tray_left.min(info.rcMonitor.right), width, px(4, dpi), &mut controls)?;
    Some(Placement {
        taskbar: taskbar as isize,
        x,
        y,
        width,
        height,
        dpi,
        foreground: foreground(taskbar, POINT { x: x + width / 2, y: top + 1 }),
    })
}

type RowControls = (i32, Vec<(i32, i32)>);

fn scan_row(taskbar: HWND, bar: &RECT, tray_left: Option<i32>, top: i32, bottom: i32) -> Option<RowControls> {
    // UI Automation can call Explorer. Run this outside the window message loop.
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return None;
        }
        let _apartment = Apartment;
        explorer_controls(taskbar, bar, tray_left, top, bottom).ok().flatten()
    }
}

unsafe fn explorer_controls(
    taskbar: HWND, bar: &RECT, native_tray_left: Option<i32>, top: i32, bottom: i32,
) -> windows::core::Result<Option<RowControls>> {
    let automation: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
    automation.SetConnectionTimeout(350)?;
    automation.SetTransactionTimeout(350)?;
    let root = automation.ElementFromHandle(AutomationHwnd(taskbar))?;
    let cache = automation.CreateCacheRequest()?;
    for property in [UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId, UIA_IsOffscreenPropertyId,
        UIA_ProcessIdPropertyId, UIA_IsKeyboardFocusablePropertyId] {
        cache.AddProperty(property)?;
    }
    let view = if native_tray_left.is_some() {
        automation.ControlViewCondition()?
    } else {
        // Win11 may host the notification area inside a XAML island.
        cache.AddProperty(UIA_ClassNamePropertyId)?;
        cache.AddProperty(UIA_AutomationIdPropertyId)?;
        let raw_view = automation.RawViewCondition()?;
        cache.SetTreeFilter(&raw_view)?;
        raw_view
    };
    let elements = root.FindAllBuildCache(TreeScope_Descendants, &view, &cache)?;
    let mut tray_left = native_tray_left;
    let mut controls = Vec::new();
    for index in 0..elements.Length()? {
        let element = elements.GetElement(index)?;
        if element.CachedIsOffscreen()?.as_bool() || element.CachedProcessId()? as u32 == std::process::id() {
            continue;
        }
        let bounds = element.CachedBoundingRectangle()?;
        if bounds.left >= bounds.right || bounds.top >= bounds.bottom || bounds.right <= bar.left
            || bounds.left >= bar.right || bounds.top >= bottom || bounds.bottom <= top {
            continue;
        }
        if native_tray_left.is_none() && bounds.left > bar.left {
            let class = element.CachedClassName()?.to_string();
            let id = element.CachedAutomationId()?.to_string();
            if class == "TrayNotifyWnd" || class.starts_with("SystemTray.")
                || matches!(id.as_str(), "SystemTrayFrame" | "NotificationAreaIcons" | "SystemTrayIcon" | "NotifyItemIcon") {
                tray_left = Some(tray_left.map_or(bounds.left, |left| left.min(bounds.left)));
            }
        }
        let kind = element.CachedControlType()?;
        if [
            UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_EditControlTypeId,
            UIA_HyperlinkControlTypeId, UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId,
            UIA_RadioButtonControlTypeId, UIA_SplitButtonControlTypeId, UIA_TabItemControlTypeId,
            UIA_TextControlTypeId,
        ].contains(&kind) || (kind == UIA_CustomControlTypeId && element.CachedIsKeyboardFocusable()?.as_bool()) {
            controls.push((bounds.left, bounds.right));
        }
    }
    Ok(tray_left.map(|left| (left, controls)))
}
