use super::{create_window, display, taskbar_layout, Badge, Placement};
use std::{ptr::null_mut, thread, time::Duration};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetPixel, ReleaseDC, SelectObject, CAPTUREBLT, SRCCOPY,
    },
    UI::{
        HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        WindowsAndMessaging::{GetCursorPos, WindowFromPoint},
    },
};

// Capture the composed desktop including layered windows, independently of the renderer's DIB.
fn desktop_pixels(p: Placement) -> Vec<u32> {
    unsafe {
        let screen = GetDC(null_mut());
        assert!(!screen.is_null(), "interactive screen DC required");
        let copy = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, p.width, p.height);
        let previous = SelectObject(copy, bitmap);
        let copied = !previous.is_null()
            && BitBlt(copy, 0, 0, p.width, p.height, screen, p.x, p.y, SRCCOPY | CAPTUREBLT) != 0;
        let mut pixels = Vec::new();
        if copied {
            for y in 0..p.height {
                for x in 0..p.width {
                    pixels.push(GetPixel(copy, x, y));
                }
            }
        }
        SelectObject(copy, previous);
        DeleteObject(bitmap);
        DeleteDC(copy);
        ReleaseDC(null_mut(), screen);
        assert!(copied && !pixels.contains(&u32::MAX), "desktop capture failed");
        pixels
    }
}

fn changed_columns(a: &[u32], b: &[u32], width: usize, columns: std::ops::Range<usize>) -> usize {
    a.iter().zip(b).enumerate().filter(|(i, (first, second))| {
        columns.contains(&(i % width)) && [0, 8, 16].iter().any(|shift| {
            let channel = |rgb: u32| (rgb >> shift) as u8;
            channel(**first).abs_diff(channel(**second)) >= 48
        })
    }).count()
}

// Run on an unlocked Windows desktop with Explorer's primary taskbar visible, MeterNest
// closed and the pointer off the taskbar. No account, saved settings or input injection needed.
#[test]
#[ignore = "requires an interactive Windows Explorer desktop"]
fn explorer_shows_icon_and_changing_percentage_without_hover() {
    // This unit test owns its test thread and temporary window.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let p = taskbar_layout::locate("64%").expect("need an available slot on the primary taskbar");
    let mut cursor = POINT::default();
    assert_ne!(unsafe { GetCursorPos(&mut cursor) }, 0);
    assert!(cursor.x < p.x || cursor.x >= p.x + p.width || cursor.y < p.y || cursor.y >= p.y + p.height,
        "move the pointer off the test area");
    let empty = desktop_pixels(p);
    let window = unsafe { create_window(p) }.expect("could not create the taskbar child");
    let _badge = Badge { window, placement: p, value: "64%".into() };
    let capture = |value| {
        assert!(display(window, p, value), "could not present {value} on Explorer");
        thread::sleep(Duration::from_millis(200));
        let center = POINT { x: p.x + p.width / 2, y: p.y + p.height / 2 };
        assert_eq!(unsafe { WindowFromPoint(center) }, window, "badge is obscured or off target");
        desktop_pixels(p)
    };
    let first = capture("64%");
    let second = capture("61%");
    let width = p.width as usize;
    let split = width / 2;
    assert!(changed_columns(&empty, &first, width, 0..split) >= 8, "M icon is not visible");
    assert!(changed_columns(&empty, &first, width, split..width) >= 8, "percentage is not visible");
    assert!(changed_columns(&first, &second, width, split..width) >= 3,
        "changing the percentage did not change the visible digits");
}
