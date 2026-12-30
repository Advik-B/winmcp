//! The layered, no-activate shield window, its tint and banner, and the
//! capture exclusion.

use std::ffi::c_void;

use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_SINGLELINE, DT_VCENTER,
    DeleteDC, DeleteObject, DrawTextW, FW_SEMIBOLD, HGDIOBJ, OUT_DEFAULT_PRECIS, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, IDC_ARROW, LoadCursorW, MA_NOACTIVATE, RegisterClassW,
    SetWindowDisplayAffinity, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE,
    WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEACTIVATE, WM_RBUTTONDOWN, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};
use winmcp_core::Rect;

pub const BANNER: &str = "Claude is working on this app, press Esc to take back control.";

const CLASS: PCWSTR = w!("WinMcpShield");
/// Claude orange, at 20 % over the app.
const TINT: [u8; 3] = [0xD9, 0x77, 0x57];
const TINT_ALPHA: u8 = 51;
const BANNER_BG: [u8; 3] = [0x1F, 0x1F, 0x1F];
const BANNER_HEIGHT: i32 = 36;

pub(crate) fn register(instance: HINSTANCE) {
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: instance,
        lpszClassName: CLASS,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) };
}

/// A hidden shield. Not topmost, not owned by the target and not
/// click-through: see "The overlay and input shield" in the whitepaper.
pub(crate) fn create(instance: HINSTANCE) -> windows::core::Result<HWND> {
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            CLASS,
            w!("WinMCP shield"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?
    };
    // Claude must never see its own banner in a capture
    if let Err(e) = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) } {
        tracing::warn!("the shield is not excluded from capture: {e}");
    }
    Ok(hwnd)
}

/// Draws the tint and the banner at `rect`'s size, and moves the shield
/// there.
pub(crate) fn render(shield: HWND, rect: Rect, dpi: u32) -> windows::core::Result<()> {
    let (w, h) = (rect.width.max(1), rect.height.max(1));
    let banner = (BANNER_HEIGHT * dpi as i32 / 96).min(h);
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                // negative: top-down rows
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let bitmap = match bitmap {
            Ok(b) => b,
            Err(e) => {
                let _ = DeleteDC(dc);
                return Err(e);
            }
        };
        // SAFETY: CreateDIBSection gave us w * h 32-bit pixels at bits
        let pixels = std::slice::from_raw_parts_mut(bits as *mut [u8; 4], (w * h) as usize);
        let tint = premultiplied(TINT, TINT_ALPHA);
        for (i, px) in pixels.iter_mut().enumerate() {
            *px = if (i as i32) < banner * w {
                bgra(BANNER_BG, 255)
            } else {
                tint
            };
        }

        let old_bitmap = SelectObject(dc, HGDIOBJ(bitmap.0));
        let font = CreateFontW(
            -(14 * dpi as i32 / 96),
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let old_font = SelectObject(dc, HGDIOBJ(font.0));
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        let mut text: Vec<u16> = BANNER.encode_utf16().collect();
        let mut area = RECT {
            left: 8,
            top: 0,
            right: w - 8,
            bottom: banner,
        };
        DrawTextW(
            dc,
            &mut text,
            &mut area,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        // GDI writes colour but zeroes alpha, and the banner is opaque
        for px in &mut pixels[..(banner * w) as usize] {
            px[3] = 255;
        }

        let res = UpdateLayeredWindow(
            shield,
            None,
            Some(&POINT {
                x: rect.x,
                y: rect.y,
            }),
            Some(&SIZE { cx: w, cy: h }),
            Some(dc),
            Some(&POINT { x: 0, y: 0 }),
            COLORREF(0),
            Some(&BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            }),
            ULW_ALPHA,
        );

        SelectObject(dc, old_font);
        SelectObject(dc, old_bitmap);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(dc);
        res
    }
}

/// UpdateLayeredWindow wants premultiplied BGRA.
fn premultiplied(rgb: [u8; 3], a: u8) -> [u8; 4] {
    let m = |c: u8| (c as u16 * a as u16 / 255) as u8;
    [m(rgb[2]), m(rgb[1]), m(rgb[0]), a]
}

fn bgra(rgb: [u8; 3], a: u8) -> [u8; 4] {
    [rgb[2], rgb[1], rgb[0], a]
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // a click must never move real focus
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            crate::clicked(hwnd.0 as isize);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiply() {
        assert_eq!(premultiplied([255, 0, 255], 51), [51, 0, 51, 51]);
        assert_eq!(
            premultiplied([0xD9, 0x77, 0x57], 255),
            [0x57, 0x77, 0xD9, 255]
        );
        assert_eq!(bgra([1, 2, 3], 4), [3, 2, 1, 4]);
    }
}
