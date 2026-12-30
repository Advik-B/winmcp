//! The shell's folder views: the desktop icons and Explorer windows, through
//! IShellWindows, IShellBrowser and IFolderView2. See "Desktop icons" in the
//! whitepaper: this is the path that reads icon positions without
//! ReadProcessMemory.

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IServiceProvider};
use windows::Win32::UI::Shell::{
    CSIDL_DESKTOP, FOLDERVIEWMODE, FVM_ICON, FVM_SMALLICON, FVM_THUMBNAIL, FVM_TILE, IFolderView2,
    IShellBrowser, IShellItem, IShellView, IShellWindows, IWebBrowserApp, SID_STopLevelBrowser,
    SIGDN, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY, SVGIO_ALLVIEW, SWC_DESKTOP,
    SWFO_NEEDDISPATCH, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, FindWindowExW, GW_CHILD, GetClassNameW, GetClientRect, GetShellWindow,
    GetWindow, IsWindowVisible,
};
use windows::core::{BOOL, Interface, w};
use winmcp_core::{Element, Rect, Source};

use super::ComError;
use super::dispatch::Variant;

/// A folder of thousands of files gives a map Claude cannot use.
const MAX_ITEMS: i32 = 1000;

/// Which shell window a top-level class is, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Desktop,
    Explorer,
}

pub fn kind(class: &str) -> Option<Kind> {
    match class {
        "Progman" | "WorkerW" => Some(Kind::Desktop),
        "CabinetWClass" => Some(Kind::Explorer),
        _ => None,
    }
}

/// An open folder view, and where its item positions are measured from.
pub(crate) struct View {
    pub fv: IFolderView2,
    /// The screen point of the list's client (0, 0). Item positions are
    /// relative to it.
    pub origin: POINT,
    /// The list's client rect, in its own coordinates.
    pub client: RECT,
}

/// Opens the folder view of the desktop, or of the Explorer window `hwnd`.
pub(crate) fn open_view(hwnd: HWND, kind: Kind) -> Result<View, ComError> {
    let view = active_view(hwnd, kind)?;
    let fv: IFolderView2 = view.cast().map_err(shell("IFolderView2"))?;
    // positions are in the client area of the list inside SHELLDLL_DefView.
    // IOleWindow::GetWindow would name it, but it is an input-synchronous
    // call, and COM refuses those across processes. So walk the windows.
    let view_hwnd = view_window(hwnd, kind).ok_or(ComError::NotFound)?;
    let list = unsafe { GetWindow(view_hwnd, GW_CHILD) }.unwrap_or(view_hwnd);
    let mut origin = POINT::default();
    let mut client = RECT::default();
    unsafe {
        let _ = ClientToScreen(list, &mut origin);
        GetClientRect(list, &mut client).map_err(shell("GetClientRect"))?;
    }
    Ok(View { fv, origin, client })
}

/// The items of the folder view in `hwnd`, with screen rects. Empty when the
/// view is in a mode without icon positions, such as Details.
pub fn items(hwnd: HWND, kind: Kind) -> Result<Vec<Element>, ComError> {
    let View { fv, origin, client } = open_view(hwnd, kind)?;

    let mode = FOLDERVIEWMODE(
        unsafe { fv.GetCurrentViewMode() }.map_err(shell("GetCurrentViewMode"))? as i32,
    );
    if ![FVM_ICON, FVM_SMALLICON, FVM_THUMBNAIL, FVM_TILE].contains(&mode) {
        return Ok(Vec::new());
    }

    let mut cell = POINT::default();
    unsafe { fv.GetSpacing(&mut cell) }.map_err(shell("GetSpacing"))?;

    let count = unsafe { fv.ItemCount(SVGIO_ALLVIEW) }.map_err(shell("ItemCount"))?;
    let mut out = Vec::new();
    for i in 0..count.min(MAX_ITEMS) {
        let Ok(pos) = position(&fv, i) else { continue };
        // scrolled out of the view
        if pos.x < client.left
            || pos.y < client.top
            || pos.x >= client.right
            || pos.y >= client.bottom
        {
            continue;
        }
        let name = unsafe { fv.GetItem::<IShellItem>(i) }
            .and_then(|item| display_name(&item))
            .unwrap_or_default();
        out.push(Element {
            id: String::new(),
            role: "listitem".into(),
            name,
            rect: Rect {
                x: origin.x + pos.x,
                y: origin.y + pos.y,
                width: cell.x.max(1),
                height: cell.y.max(1),
            },
            source: Source::Com,
            confidence: None,
        });
    }
    Ok(out)
}

pub(crate) fn shell(step: &'static str) -> impl Fn(windows::core::Error) -> ComError {
    move |e| ComError::Shell(format!("{step}: {}", e.message()))
}

/// The shell view of the desktop, or of the Explorer window `hwnd`.
fn active_view(hwnd: HWND, kind: Kind) -> Result<IShellView, ComError> {
    let windows: IShellWindows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }
        .map_err(shell("ShellWindows"))?;
    let disp = match kind {
        Kind::Desktop => {
            let loc = Variant::i32(CSIDL_DESKTOP as i32);
            let root = Variant::empty();
            let mut found = 0;
            unsafe {
                windows.FindWindowSW(&loc.0, &root.0, SWC_DESKTOP, &mut found, SWFO_NEEDDISPATCH)
            }
            .map_err(shell("FindWindowSW"))?
        }
        Kind::Explorer => {
            let count = unsafe { windows.Count() }.map_err(shell("Count"))?;
            (0..count)
                .filter_map(|i| unsafe { windows.Item(&Variant::i32(i).0) }.ok())
                .find(|disp| {
                    disp.cast::<IWebBrowserApp>()
                        .and_then(|app| unsafe { app.HWND() })
                        .is_ok_and(|h| h.0 == hwnd.0 as isize)
                })
                .ok_or(ComError::NotFound)?
        }
    };
    let provider: IServiceProvider = disp.cast().map_err(shell("IServiceProvider"))?;
    let browser: IShellBrowser =
        unsafe { provider.QueryService(&SID_STopLevelBrowser) }.map_err(shell("QueryService"))?;
    unsafe { browser.QueryActiveShellView() }.map_err(shell("QueryActiveShellView"))
}

/// The visible SHELLDLL_DefView under `top`. The desktop's sits under
/// Progman, or under a WorkerW on older builds. An Explorer window has one per
/// tab, and only the current tab's is visible.
fn view_window(top: HWND, kind: Kind) -> Option<HWND> {
    let mut tops = vec![top];
    if kind == Kind::Desktop {
        tops.push(unsafe { GetShellWindow() });
        let mut after = None;
        while let Ok(w) = unsafe { FindWindowExW(None, after, w!("WorkerW"), None) } {
            if w.0.is_null() {
                break;
            }
            tops.push(w);
            after = Some(w);
        }
    }
    tops.into_iter().find_map(|t| {
        let mut found = HWND::default();
        unsafe {
            let _ = EnumChildWindows(
                Some(t),
                Some(find_def_view),
                LPARAM(&mut found as *mut HWND as isize),
            );
        }
        (!found.0.is_null()).then_some(found)
    })
}

unsafe extern "system" fn find_def_view(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) }.max(0) as usize;
    if String::from_utf16_lossy(&buf[..n]) == "SHELLDLL_DefView"
        && unsafe { IsWindowVisible(hwnd) }.as_bool()
    {
        // SAFETY: lparam is the &mut HWND that view_window passed in
        unsafe { *(lparam.0 as *mut HWND) = hwnd };
        return false.into();
    }
    true.into()
}

pub(crate) fn position(fv: &IFolderView2, i: i32) -> windows::core::Result<POINT> {
    unsafe {
        let pidl = fv.Item(i)?;
        let pos = fv.GetItemPosition(pidl);
        CoTaskMemFree(Some(pidl as *const _));
        pos
    }
}

pub(crate) fn display_name(item: &IShellItem) -> windows::core::Result<String> {
    name_of(item, SIGDN_NORMALDISPLAY)
}

/// The name that tells two items apart, such as a full file path, or
/// `::{645FF040-...}` for the Recycle Bin.
pub(crate) fn parsing_name(item: &IShellItem) -> windows::core::Result<String> {
    name_of(item, SIGDN_DESKTOPABSOLUTEPARSING)
}

fn name_of(item: &IShellItem, kind: SIGDN) -> windows::core::Result<String> {
    unsafe {
        let name = item.GetDisplayName(kind)?;
        let text = name.to_string().unwrap_or_default();
        CoTaskMemFree(Some(name.0 as *const _));
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes() {
        assert_eq!(kind("Progman"), Some(Kind::Desktop));
        assert_eq!(kind("CabinetWClass"), Some(Kind::Explorer));
        assert_eq!(kind("Notepad"), None);
    }

    /// Reads the real desktop. It needs no foreground: the shell answers
    /// whether the desktop is covered or not.
    #[test]
    fn reads_the_desktop() {
        // physical pixels, as in winmcp.exe
        let _ = unsafe {
            windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
                windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
        };
        super::super::join_mta();
        let desktop = unsafe { GetShellWindow() };
        let items = items(desktop, Kind::Desktop).unwrap_or_else(|e| panic!("{e}"));
        // an empty desktop is possible, but every item must be well formed
        for el in &items {
            assert_eq!(el.source, Source::Com);
            assert!(!el.name.is_empty(), "{el:?}");
            assert!(el.rect.width > 0 && el.rect.height > 0, "{el:?}");
        }
        eprintln!("{} desktop items", items.len());
    }
}
