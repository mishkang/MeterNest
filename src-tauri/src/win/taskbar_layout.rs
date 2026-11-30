use super::taskbar_render::foreground;
use std::ptr::null_mut;
use windows::Win32::{
    Foundation::HWND as AutomationHwnd,
    System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
    UI::Accessibility::{
        CUIAutomation8, IUIAutomation2, TreeScope_Descendants, UIA_BoundingRectanglePropertyId,
        UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_ControlTypePropertyId,
        UIA_EditControlTypeId, UIA_HyperlinkControlTypeId, UIA_IsOffscreenPropertyId,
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
    let notification = visible_rect(tray)?;
    let dpi = unsafe { GetDpiForWindow(taskbar) }.max(96);
    let height = px(28, dpi);
    if notification.bottom - notification.top < height
        || bar.right - bar.left <= bar.bottom - bar.top
        || notification.left <= bar.left
    {
        return None;
    }

    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let monitor = unsafe { MonitorFromWindow(taskbar, MONITOR_DEFAULTTONULL) };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let mut row = RECT {
        top: notification.top.max(bar.top).max(info.rcMonitor.top),
        bottom: notification.bottom.min(bar.bottom).min(info.rcMonitor.bottom),
        ..notification
    };
    if row.bottom - row.top < height {
        return None;
    }

    // Reserve a readable width for the full value, including every decimal digit.
    let width = px(30 + 8 * i32::try_from(value.chars().count()).ok()?, dpi);
    row.right = notification.left - px(4, dpi);
    row.left = row.right - width;
    if row.left < bar.left.max(info.rcMonitor.left) {
        return None;
    }
    if !unoccupied(taskbar, &bar, &row) {
        return None;
    }
    Some(Placement {
        taskbar: taskbar as isize,
        x: row.left,
        y: row.top + (row.bottom - row.top - height) / 2,
        width,
        height,
        dpi,
        foreground: foreground(taskbar, POINT { x: (row.left + row.right) / 2, y: row.top + 1 }),
    })
}

fn unoccupied(taskbar: HWND, bar: &RECT, space: &RECT) -> bool {
    // UI Automation can call Explorer. Run this outside the window message loop.
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return false;
        }
        let _apartment = Apartment;
        occupied(taskbar, bar, space).is_ok_and(|occupied| !occupied)
    }
}

unsafe fn occupied(taskbar: HWND, bar: &RECT, space: &RECT) -> windows::core::Result<bool> {
    let automation: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
    automation.SetConnectionTimeout(350)?;
    automation.SetTransactionTimeout(350)?;
    let root = automation.ElementFromHandle(AutomationHwnd(taskbar))?;
    let cache = automation.CreateCacheRequest()?;
    for property in [UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId, UIA_IsOffscreenPropertyId] {
        cache.AddProperty(property)?;
    }
    let elements = root.FindAllBuildCache(TreeScope_Descendants, &automation.ControlViewCondition()?, &cache)?;
    let mut found_taskbar_controls = false;
    for index in 0..elements.Length()? {
        let element = elements.GetElement(index)?;
        // Containers and backgrounds span blank space. Inspect the controls inside them.
        if ![
            UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_EditControlTypeId,
            UIA_HyperlinkControlTypeId, UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId,
            UIA_RadioButtonControlTypeId, UIA_SplitButtonControlTypeId, UIA_TabItemControlTypeId,
            UIA_TextControlTypeId,
        ].contains(&element.CachedControlType()?)
            || element.CachedIsOffscreen()?.as_bool()
        {
            continue;
        }
        let bounds = element.CachedBoundingRectangle()?;
        if bounds.left >= bounds.right || bounds.top >= bounds.bottom {
            continue;
        }
        if bounds.right <= space.right && bounds.left >= bar.left
            && bounds.top < bar.bottom && bounds.bottom > bar.top
        {
            found_taskbar_controls = true;
        }
        if bounds.left < space.right && bounds.right > space.left
            && bounds.top < space.bottom && bounds.bottom > space.top
        {
            return Ok(true);
        }
    }
    // Without any taskbar controls to corroborate the layout, keep the tray icon.
    Ok(!found_taskbar_controls)
}
