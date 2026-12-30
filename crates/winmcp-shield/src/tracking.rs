//! Event-driven tracking: WinEvent hooks keep each shield on the DWM frame
//! bounds of its target and just above it in z-order.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MINIMIZEEND, GW_HWNDPREV, GWL_EXSTYLE, GetWindow, GetWindowLongW, HWND_TOP,
    WINEVENT_OUTOFCONTEXT, WS_EX_TOPMOST,
};

/// Where the shield goes in z-order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    /// Nothing normal is above the target: go to the top of the normal band.
    Top,
    /// Directly under this window, which puts the shield directly over the
    /// target. SetWindowPos inserts a window below hwndInsertAfter.
    Under(isize),
}

/// `above` is the window right above the target (not our own shield) and
/// whether it is topmost. Going under a topmost window would make the shield
/// topmost too, and then it would cover the person's work.
pub(crate) fn slot(above: Option<(isize, bool)>) -> Slot {
    match above {
        Some((hwnd, false)) => Slot::Under(hwnd),
        _ => Slot::Top,
    }
}

/// The hwndInsertAfter that puts `shield` directly above `target`.
pub(crate) fn insert_after(target: HWND, shield: HWND) -> HWND {
    let above = |h: HWND| {
        unsafe { GetWindow(h, GW_HWNDPREV) }
            .ok()
            .filter(|p| !p.0.is_null())
    };
    let mut prev = above(target);
    if prev == Some(shield) {
        prev = above(shield);
    }
    let topmost = |h: HWND| unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
    match slot(prev.map(|p| (p.0 as isize, topmost(p)))) {
        Slot::Top => HWND_TOP,
        Slot::Under(h) => HWND(h as *mut _),
    }
}

/// Hooks the events the shields follow: foreground, minimize start and end
/// in the system range, and destroy through location change in the object
/// range (show, hide, reorder and location change are in there).
pub(crate) fn hook() -> [HWINEVENTHOOK; 2] {
    let flags = WINEVENT_OUTOFCONTEXT;
    unsafe {
        [
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_MINIMIZEEND,
                None,
                Some(on_event),
                0,
                0,
                flags,
            ),
            SetWinEventHook(
                EVENT_OBJECT_DESTROY,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(on_event),
                0,
                0,
                flags,
            ),
        ]
    }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    thread: u32,
    _time: u32,
) {
    // events we raised by moving a shield would only move it again
    if thread == unsafe { GetCurrentThreadId() } {
        return;
    }
    crate::event(event, hwnd.0 as isize, object, child);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_rules() {
        assert_eq!(slot(None), Slot::Top);
        assert_eq!(slot(Some((0x10, false))), Slot::Under(0x10));
        assert_eq!(slot(Some((0x10, true))), Slot::Top);
    }
}
