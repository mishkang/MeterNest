use super::taskbar_layout::{self, Placement};
use super::taskbar_render;
use crate::core::{Core, CoreHandle};
use crate::monitor;
use std::{
    cell::{OnceCell, RefCell},
    ptr::{null, null_mut},
    sync::{atomic::{AtomicBool, Ordering}, Mutex},
    time::Duration,
};
use tauri::{menu::ContextMenu, AppHandle, Manager, PhysicalPosition, PhysicalSize};
use tokio::sync::Notify;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext},
            WindowsAndMessaging::*,
        },
    },
};

#[derive(Default)]
struct Readout {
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
}

pub fn start_readout(app: &tauri::App) {
    let app = app.handle().clone();
    APP.with(|slot| { let _ = slot.set(app.clone()); });
    app.manage(Readout::default());
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some("MeterNest"));
    }
    tauri::async_runtime::spawn(async move {
        let readout = app.state::<Readout>();
        while !readout.disposed.load(Ordering::Relaxed) {
            let value = readout.value.lock().unwrap().clone();
            if value.is_empty() {
                readout.changed.notified().await;
                continue;
            }
            let text = value.clone();
            let placement = tokio::task::spawn_blocking(move || taskbar_layout::locate(&text))
                .await.ok().flatten();
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let readout = handle.state::<Readout>();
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
    if let Some(state) = app.try_state::<Readout>() {
        state.disposed.store(true, Ordering::Relaxed);
        state.changed.notify_one();
        *state.anchor.lock().unwrap() = None;
    }
    BADGE.with(|badge| { badge.borrow_mut().take(); });
}

pub(super) fn icon_rect(app: &AppHandle) -> Option<tauri::Rect> {
    app.tray_by_id("main")?.rect().ok().flatten()
}

pub(super) fn readout_rect(app: &AppHandle) -> Option<tauri::Rect> {
    let window = (*app.try_state::<Readout>()?.anchor.lock().ok()?)? as HWND;
    let mut rect = RECT::default();
    if unsafe { IsWindowVisible(window) == 0 || GetWindowRect(window, &mut rect) == 0 }
        || rect.right <= rect.left || rect.bottom <= rect.top
    {
        return None;
    }
    Some(tauri::Rect {
        position: PhysicalPosition::new(rect.left, rect.top).into(),
        size: PhysicalSize::new((rect.right - rect.left) as u32, (rect.bottom - rect.top) as u32).into(),
    })
}

pub fn update_value(core: &mut Core, title: &str) {
    let app = &core.app;
    let state = app.state::<Readout>();
    {
        let mut value = state.value.lock().unwrap();
        if *value == title {
            return;
        }
        title.clone_into(&mut value);
    }
    state.changed.notify_one();
    if let Some(tray) = app.tray_by_id("main") {
        let tip = if title.is_empty() { "MeterNest".to_owned() } else { format!("MeterNest · {title}") };
        let _ = tray.set_tooltip(Some(tip));
    }
    if title.is_empty() {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if handle.state::<Readout>().value.lock().unwrap().is_empty() {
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
                if current.placement == placement && current.value == value {
                    return Some(current.window as isize);
                }
                if unsafe { taskbar_render::draw(current.window, placement, value) }
                    && hit_target(current.window, placement) {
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
        let current = Badge { window, placement, value: value.to_owned() };
        if !unsafe { taskbar_render::draw(window, placement, value) } {
            return None;
        }
        unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
        if !hit_target(window, placement) {
            return None;
        }
        *badge = Some(current);
        Some(window as isize)
    });
    let state = app.state::<Readout>();
    let switched = {
        let mut anchor = state.anchor.lock().unwrap();
        let switched = anchor.is_some() != window.is_some();
        *anchor = window;
        switched
    };
    if switched {
        if let Some(tray) = app.tray_by_id("main") {
            let _ = tray.set_visible(window.is_none());
        }
    }
}

fn hit_target(window: HWND, placement: Placement) -> bool {
    // Only retire the tray icon after the badge is reachable inside Explorer.
    let center = POINT { x: placement.x + placement.width / 2, y: placement.y + placement.height / 2 };
    unsafe { WindowFromPoint(center) == window }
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
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOPARENTNOTIFY, class, w!("MeterNest"), WS_CHILD,
        0, 0, placement.width, placement.height, parent, null_mut(), instance, null(),
    );
    SetThreadDpiAwarenessContext(previous);
    (!window.is_null()).then_some(window)
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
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
                let _ = core.app.run_on_main_thread(move || show_menu(&app, language, x, y));
            })
        }
        _ => return DefWindowProcW(window, message, wparam, lparam),
    };
    APP.with(|app| {
        if let Some(state) = app.get().and_then(|app| app.try_state::<CoreHandle>()) {
            state.post_job(job);
        }
    });
    0
}

fn show_menu(app: &AppHandle, language: &str, x: i32, y: i32) {
    let Some(tray) = app.tray_by_id("main") else { return };
    let Ok(owner) = tray.with_inner_tray_icon(|tray| tray.window_handle() as isize) else { return };
    let Ok(menu) = crate::tray_menu(app, language) else { return };
    let (Ok(raw_menu), Ok(items)) = (menu.hpopupmenu(), menu.items()) else { return };
    let owner = owner as HWND;
    let hmenu = raw_menu as HMENU;
    unsafe {
        SetForegroundWindow(owner);
        let command = TrackPopupMenuEx(hmenu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
            x, y, owner, null());
        PostMessageW(owner, WM_NULL, 0, 0);
        if command != 0 {
            if let Some((_, item)) = items.iter().enumerate().find(|(index, _)| GetMenuItemID(hmenu, *index as i32) == command as u32) {
                crate::handle_tray_action(app, item.id().as_ref());
            }
        }
    }
}
