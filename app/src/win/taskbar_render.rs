use super::taskbar_layout::{px, Placement};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{
        GetAncestor, UpdateLayeredWindow, WindowFromPoint, GA_ROOT, ULW_ALPHA,
    },
};
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

pub(super) fn foreground(taskbar: HWND, sample: POINT) -> u8 {
    let color = unsafe {
        let screen = GetDC(null_mut());
        let pixel = if !screen.is_null() && GetAncestor(WindowFromPoint(sample), GA_ROOT) == taskbar {
            GetPixel(screen, sample.x, sample.y)
        } else {
            u32::MAX
        };
        if !screen.is_null() {
            ReleaseDC(null_mut(), screen);
        }
        pixel
    };
    if color == u32::MAX {
        return system_foreground();
    }
    let [r, g, b, _] = color.to_le_bytes().map(|value| (f64::from(value) / 255.0).powf(2.2));
    let light = r * 0.213 + g * 0.715 + b * 0.072 >= 0.18;
    if light { 25 } else { 245 }
}

pub(super) fn system_foreground() -> u8 {
    let light = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .and_then(|key| key.get_value::<u32, _>("SystemUsesLightTheme"))
        .unwrap_or(1) != 0;
    if light { 25 } else { 245 }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u8,
}

impl Surface {
    unsafe fn new(width: i32, height: i32) -> Option<Self> {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let previous = if bitmap.is_null() { null_mut() } else { SelectObject(dc, bitmap) };
        let surface = Self { dc, bitmap, previous, pixels: bits.cast() };
        (!previous.is_null() && !bits.is_null()).then_some(surface)
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            DeleteDC(self.dc);
        }
    }
}

pub(super) unsafe fn draw(window: HWND, placement: Placement, value: &str) -> bool {
    let Placement { width, height, dpi, foreground, .. } = placement;
    let Some(surface) = Surface::new(width, height) else { return false };
    std::ptr::write_bytes(surface.pixels, 0, (width * height * 4) as usize);
    let mut text: Vec<u16> = value.encode_utf16().collect();
    let font = CreateFontW(
        -px(12, dpi), 0, 0, 0, FW_SEMIBOLD as i32, 0, 0, 0, DEFAULT_CHARSET.into(),
        OUT_DEFAULT_PRECIS.into(), CLIP_DEFAULT_PRECIS.into(), ANTIALIASED_QUALITY.into(),
        DEFAULT_PITCH.into(), windows_sys::core::w!("Segoe UI"),
    );
    if font.is_null() {
        return false;
    }
    let previous_font = SelectObject(surface.dc, font);
    let mut text_size = SIZE::default();
    let measured = GetTextExtentPoint32W(surface.dc, text.as_ptr(), text.len() as i32, &mut text_size);
    let icon_size = px(18, dpi);
    let gap = px(5, dpi);
    let content_width = icon_size + gap + text_size.cx;
    if measured == 0 || content_width > width {
        SelectObject(surface.dc, previous_font);
        DeleteObject(font);
        return false;
    }
    let icon_x = (width - content_width) / 2;
    let mut text_bounds = RECT { left: icon_x + icon_size + gap, top: 0, right: width, bottom: height };
    SetBkMode(surface.dc, TRANSPARENT as i32);
    SetTextColor(surface.dc, 0x00ff_ffff);
    DrawTextW(surface.dc, text.as_mut_ptr(), text.len() as i32, &mut text_bounds, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
    GdiFlush();
    SelectObject(surface.dc, previous_font);
    DeleteObject(font);

    let pixels = std::slice::from_raw_parts_mut(surface.pixels, (width * height * 4) as usize);
    for pixel in pixels.chunks_exact_mut(4) {
        apply_alpha(pixel, foreground, pixel[2]);
    }
    let icon = crate::monitor::tray_icon::rasterize(3);
    let icon_y = (height - icon_size) / 2;
    for row in 0..icon_size {
        for col in 0..icon_size {
            let alpha = icon[((row * 54 / icon_size * 54 + col * 54 / icon_size) * 4 + 3) as usize];
            let offset = (((icon_y + row) * width + icon_x + col) * 4) as usize;
            apply_alpha(&mut pixels[offset..offset + 4], foreground, alpha);
        }
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8,
    };
    UpdateLayeredWindow(
        window, null_mut(), std::ptr::null(), &SIZE { cx: width, cy: height },
        surface.dc, &POINT { x: 0, y: 0 }, 0, &blend, ULW_ALPHA,
    ) != 0
}

fn apply_alpha(pixel: &mut [u8], foreground: u8, coverage: u8) {
    // Alpha of 1 makes the whitespace inside the badge clickable.
    let channel = (u16::from(foreground) * u16::from(coverage) / 255) as u8;
    pixel.copy_from_slice(&[channel, channel, channel, coverage.max(1)]);
}
