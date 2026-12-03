use super::taskbar_layout::{self, Placement};
use super::{taskbar_render, tray_percentage};
#[cfg(test)]
#[path = "taskbar_desktop_test.rs"]
mod desktop_test;
use crate::core::Core;
use crate::desktop::{AppHandle, PhysicalPosition, PhysicalSize};
use crate::monitor;
use muda::ContextMenu;
use std::{
    cell::{Cell, OnceCell, RefCell},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};
use tokio::sync::Notify;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::ScreenToClient,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext},
            WindowsAndMessaging::*,
        },
    },
};

#[derive(Default)]
pub(crate) struct Readout {
    value: Mutex<String>,
    anchor: Mutex<Option<isize>>,
    changed: Notify,
    disposed: AtomicBool,
}

struct Badge {
    window: HWND,
    placement: Placement,
    value: String,
}

impl Drop for Badge {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

thread_local! {
    static APP: OnceCell<AppHandle> = const { OnceCell::new() };
    static BADGE: RefCell<Option<Badge>> = const { RefCell::new(None) };
    static COMPACT_ICON: Cell<Option<(u8, u8)>> = const { Cell::new(None) };
}

pub fn start_readout(app: &AppHandle) {
    let app = app.clone();
    APP.with(|slot| {
        let _ = slot.set(app.clone());
    });
    if let Some(tray) = app.tray() {
        let _ = tray.set_tooltip("MeterNest");
    }
    app.runtime().clone().spawn(async move {
        let readout = app.readout();
        while !readout.disposed.load(Ordering::Relaxed) {
            let value = readout.value.lock().unwrap().clone();
            if value.is_empty() {
                readout.changed.notified().await;
                continue;
            }
            let text = value.clone();
            let placement = tokio::task::spawn_blocking(move || taskbar_layout::locate(&text))
                .await
                .ok()
                .flatten();
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let readout = handle.readout();
                let current = *readout.value.lock().unwrap() == value;
                if current && !readout.disposed.load(Ordering::Relaxed) {
                    apply(&handle, &value, placement);
                }
            });
            tokio::select! {
                _ = readout.changed.notified() => {},
                _ = tokio::time::sleep(Duration::from_millis(950)) => {},
            }
        }
    });
}

pub fn dispose_readout(app: &AppHandle) {
    let readout = app.readout();
    readout.disposed.store(true, Ordering::Relaxed);
    readout.changed.notify_one();
    *readout.anchor.lock().unwrap() = None;
    BADGE.with(|badge| {
        badge.borrow_mut().take();
    });
}

pub(super) fn icon_rect(app: &AppHandle) -> Option<tray_icon::Rect> {
    app.tray()?.rect()
}

pub(super) fn readout_rect(app: &AppHandle) -> Option<tray_icon::Rect> {
    let window = (*app.readout().anchor.lock().ok()?)? as HWND;
    let mut rect = RECT::default();
    if unsafe { IsWindowVisible(window) == 0 || GetWindowRect(window, &mut rect) == 0 }
        || rect.right <= rect.left
        || rect.bottom <= rect.top
    {
        return None;
    }
    Some(tray_icon::Rect {
        position: PhysicalPosition::new(f64::from(rect.left), f64::from(rect.top)),
        size: PhysicalSize::new(
            (rect.right - rect.left) as u32,
            (rect.bottom - rect.top) as u32,
        ),
    })
}

pub fn update_value(core: &mut Core, title: &str) {
    let app = &core.app;
    let state = app.readout();
    {
        let mut value = state.value.lock().unwrap();
        if *value == title {
            return;
        }
        title.clone_into(&mut value);
    }
    state.changed.notify_one();
    if let Some(tray) = app.tray() {
        let tip = if title.is_empty() {
            "MeterNest".to_owned()
        } else {
            format!("MeterNest · {title}")
        };
        let _ = tray.set_tooltip(tip);
    }
    if title.is_empty() {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if handle.readout().value.lock().unwrap().is_empty() {
                apply(&handle, "", None);
            }
        });
    }
}

fn apply(app: &AppHandle, value: &str, placement: Option<Placement>) {
    let window = BADGE.with(|slot| {
        let mut badge = slot.borrow_mut();
        let Some(placement) = placement else {
            badge.take();
            return None;
        };
        if let Some(current) = badge.as_mut() {
            if unsafe { GetParent(current.window) } == placement.taskbar as HWND {
                if current.placement == placement
                    && current.value == value
                    && hit_target(current.window, placement)
                {
                    return Some(current.window as isize);
                }
                if display(current.window, placement, value) {
                    current.placement = placement;
                    value.clone_into(&mut current.value);
                    return Some(current.window as isize);
                }
                badge.take();
                return None;
            }
        }
        badge.take();
        let window = unsafe { create_window(placement) }?;
        let current = Badge {
            window,
            placement,
            value: value.to_owned(),
        };
        if !display(window, placement, value) {
            return None;
        }
        *badge = Some(current);
        Some(window as isize)
    });
    let state = app.readout();
    let switched = {
        let mut anchor = state.anchor.lock().unwrap();
        let switched = anchor.is_some() != window.is_some();
        *anchor = window;
        switched
    };
    if let Some(tray) = app.tray() {
        if switched {
            let _ = tray.set_visible(window.is_none());
        }
        if window.is_none() {
            let icon = tray_percentage::compact_percent(value)
                .map(|percent| (percent, taskbar_render::system_foreground()));
            COMPACT_ICON.with(|current| {
                if current.get() == icon {
                    return;
                }
                let image = icon.map(|(percent, ink)| {
                    (
                        tray_percentage::icon_rgba(percent, ink),
                        tray_percentage::SIZE,
                        tray_percentage::SIZE,
                    )
                });
                if tray.set_icon(image).is_ok() {
                    current.set(icon);
                }
            });
        }
    }
}

fn display(window: HWND, placement: Placement, value: &str) -> bool {
    let mut origin = POINT {
        x: placement.x,
        y: placement.y,
    };
    unsafe {
        ScreenToClient(placement.taskbar as HWND, &mut origin) != 0
            && taskbar_render::draw(window, placement, value)
            && SetWindowPos(
                window,
                HWND_TOP,
                origin.x,
                origin.y,
                placement.width,
                placement.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            ) != 0
            && hit_target(window, placement)
    }
}

fn hit_target(window: HWND, placement: Placement) -> bool {
    // A menu above Explorer should not invalidate a correctly stacked child.
    let parent = placement.taskbar as HWND;
    let center = POINT {
        x: placement.x + placement.width / 2,
        y: placement.y + placement.height / 2,
    };
    let mut client = center;
    unsafe {
        if ScreenToClient(parent, &mut client) == 0
            || ChildWindowFromPointEx(
                parent,
                client,
                CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT,
            ) != window
        {
            return false;
        }
        let hit = WindowFromPoint(center);
        hit == window || (!hit.is_null() && GetAncestor(hit, GA_ROOT) != parent)
    }
}

unsafe fn create_window(placement: Placement) -> Option<HWND> {
    let parent = placement.taskbar as HWND;
    let instance = GetModuleHandleW(null());
    let class = w!("MeterNestTaskbarReadout");
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hCursor: LoadCursorW(null_mut(), IDC_HAND),
        lpszClassName: class,
        ..Default::default()
    });

    // Match Explorer's DPI context only during child creation.
    let dpi = GetWindowDpiAwarenessContext(parent);
    let previous = SetThreadDpiAwarenessContext(dpi);
    if previous.is_null() {
        return None;
    }
    let window = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOPARENTNOTIFY,
        class,
        w!("MeterNest"),
        WS_CHILD,
        0,
        0,
        placement.width,
        placement.height,
        parent,
        null_mut(),
        instance,
        null(),
    );
    SetThreadDpiAwarenessContext(previous);
    (!window.is_null()).then_some(window)
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    let job: crate::core::Job = match message {
        WM_LBUTTONDOWN => Box::new(monitor::on_tray_left_press),
        WM_LBUTTONUP => Box::new(monitor::on_tray_left_release),
        WM_RBUTTONUP => {
            let mut point = POINT::default();
            GetCursorPos(&mut point);
            let (x, y) = (point.x, point.y);
            Box::new(move |core| {
                monitor::hide_panel(core);
                let language = crate::i18n::resolve(&core.prefs());
                let app = core.app.clone();
                let _ = core
                    .app
                    .run_on_main_thread(move || show_menu(&app, language, x, y));
            })
        }
        _ => return DefWindowProcW(window, message, wparam, lparam),
    };
    APP.with(|app| {
        if let Some(state) = app.get().and_then(AppHandle::core) {
            state.post_job(job);
        }
    });
    0
}

fn show_menu(app: &AppHandle, language: &str, x: i32, y: i32) {
    let Some(tray) = app.tray() else { return };
    let Ok(owner) = tray.hwnd() else { return };
    let Ok(menu) = crate::tray_menu(language) else {
        return;
    };
    let (raw_menu, items) = (menu.hpopupmenu(), menu.items());
    let owner = owner as HWND;
    let hmenu = raw_menu as HMENU;
    unsafe {
        SetForegroundWindow(owner);
        let command = TrackPopupMenuEx(
            hmenu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
            x,
            y,
            owner,
            null(),
        );
        PostMessageW(owner, WM_NULL, 0, 0);
        if command != 0 {
            if let Some((_, item)) = items
                .iter()
                .enumerate()
                .find(|(index, _)| GetMenuItemID(hmenu, *index as i32) == command as u32)
            {
                crate::handle_tray_action(app, item.id().as_ref());
            }
        }
    }
}
