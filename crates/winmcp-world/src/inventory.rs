//! Every top-level window: HWND, PID, image path, class, title, rect,
//! z-order, visibility and DPI context.

use std::ffi::c_void;
use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetShellWindow,
    GetWindow, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PWSTR};
use winmcp_core::{Rect, WindowInfo};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InventoryError {
    #[error("`{0}` is not a window id. Use an id from the window list, such as 0x1a2b")]
    BadId(String),
    #[error("no capturable window has the id {0}. List the windows again")]
    NoSuchWindow(String),
    #[error("{0} belongs to WinMCP itself, and WinMCP never acts on its own windows")]
    OwnWindow(String),
}

/// The windows Claude can capture, front to back.
pub fn list() -> Vec<WindowInfo> {
    let mut hwnds: Vec<HWND> = Vec::new();
    // Err only means the callback stopped early, and it never does
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut hwnds as *mut _ as isize)) };

    let own = std::process::id();
    let mut out = Vec::new();
    for hwnd in hwnds {
        if let Some(mut info) = read(hwnd)
            && info.pid != own
        {
            info.z = out.len() as u32;
            out.push(info);
        }
    }
    out
}

/// Looks up one window by its id, with the same filters as [`list`].
///
/// `z` is left at 0, because finding it means walking every window.
pub fn resolve(id: &str) -> Result<(HWND, WindowInfo), InventoryError> {
    let hwnd = id_to_hwnd(id).ok_or_else(|| InventoryError::BadId(id.into()))?;
    let canonical = hwnd_to_id(hwnd);
    let is_top_level =
        unsafe { IsWindow(Some(hwnd)) }.as_bool() && unsafe { GetAncestor(hwnd, GA_ROOT) } == hwnd;
    if !is_top_level {
        return Err(InventoryError::NoSuchWindow(canonical));
    }
    let info = read(hwnd).ok_or_else(|| InventoryError::NoSuchWindow(canonical.clone()))?;
    if info.pid == std::process::id() {
        return Err(InventoryError::OwnWindow(canonical));
    }
    Ok((hwnd, info))
}

/// The windows that own `hwnd`, nearest first: a dialog's main window, and
/// so on up. Hidden owners are left out, as in [`list`].
pub fn owner_chain(hwnd: HWND) -> Vec<WindowInfo> {
    let mut out = Vec::new();
    let mut cur = hwnd;
    // owner loops should not exist, but don't trust another process
    for _ in 0..16 {
        let Ok(owner) = (unsafe { GetWindow(cur, GW_OWNER) }) else {
            break;
        };
        if owner.0.is_null() {
            break;
        }
        if let Some(info) = read(owner) {
            out.push(info);
        }
        cur = owner;
    }
    out
}

pub fn hwnd_to_id(hwnd: HWND) -> String {
    format!("{:#x}", hwnd.0 as usize)
}

pub fn id_to_hwnd(id: &str) -> Option<HWND> {
    let hex = id.strip_prefix("0x").or_else(|| id.strip_prefix("0X"))?;
    let n = usize::from_str_radix(hex, 16).ok()?;
    (n != 0).then_some(HWND(n as *mut c_void))
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Vec that list passed in, alive for the whole enum
    let hwnds = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    hwnds.push(hwnd);
    true.into()
}

/// None when the window is not one Claude should see: hidden, cloaked
/// (another virtual desktop, a suspended UWP app), a tool window, or empty.
fn read(hwnd: HWND) -> Option<WindowInfo> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
            return None;
        }
        // the desktop is a tool window, but the shell COM source can read it
        let desktop = hwnd == GetShellWindow();
        if !desktop && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
            return None;
        }
        let rect = frame_bounds(hwnd)?;
        let minimized = IsIconic(hwnd).as_bool();
        // a minimized window keeps a tiny rect offscreen, but it is still a real window
        if !minimized && (rect.width <= 0 || rect.height <= 0) {
            return None;
        }

        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut buf = [0u16; 512];
        let n = GetClassNameW(hwnd, &mut buf).max(0) as usize;
        let class = String::from_utf16_lossy(&buf[..n]);
        let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        let title = String::from_utf16_lossy(&buf[..n]);

        Some(WindowInfo {
            id: hwnd_to_id(hwnd),
            pid,
            image_path: image_path(pid).unwrap_or_default(),
            class,
            title,
            rect,
            z: 0,
            dpi: GetDpiForWindow(hwnd),
            minimized,
        })
    }
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        )
    };
    ok.is_ok() && cloaked != 0
}

/// GetWindowRect includes the invisible resize border, so use the DWM frame.
pub fn frame_bounds(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    Some(Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    })
}

/// None for processes we may not open, such as elevated ones.
fn image_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let res = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        res.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_round_trip() {
        let hwnd = HWND(0x1a2b3c as *mut c_void);
        assert_eq!(hwnd_to_id(hwnd), "0x1a2b3c");
        assert_eq!(id_to_hwnd("0x1a2b3c"), Some(hwnd));
        assert_eq!(id_to_hwnd("0X1A2B3C"), Some(hwnd));
    }

    #[test]
    fn bad_ids() {
        for id in ["", "0x", "1a2b", "0xzz", "nope", "0x0", "-0x1"] {
            assert_eq!(id_to_hwnd(id), None, "{id}");
        }
    }

    #[test]
    fn bad_id_is_refused() {
        assert_eq!(
            resolve("nope").unwrap_err(),
            InventoryError::BadId("nope".into())
        );
    }

    #[test]
    fn dead_hwnd_is_refused() {
        // handles are multiples of 2 and never this low
        assert_eq!(
            resolve("0x1").unwrap_err(),
            InventoryError::NoSuchWindow("0x1".into())
        );
    }

    #[test]
    fn list_is_front_to_back_and_skips_us() {
        let windows = list();
        for (i, w) in windows.iter().enumerate() {
            assert_eq!(w.z, i as u32);
            assert_ne!(w.pid, std::process::id());
            assert!(w.id.starts_with("0x"));
        }
    }
}
