//! Tests that act on the real desktop. They are ignored by default and need
//! approval: run them with `uv run tools/itest.py`.

mod support;

use std::process::Command;
use std::time::{Duration, Instant};

use support::{KillOnDrop, WINMCP, require_approval};
use windows::Win32::Foundation::{FALSE, HWND, LPARAM, TRUE};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::BOOL;

struct Search<'a> {
    pid: u32,
    title: &'a str,
    found: bool,
}

unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Search that has_window passed in, alive for the whole enum
    let s = unsafe { &mut *(lparam.0 as *mut Search) };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid != s.pid || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return TRUE;
    }
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
    if String::from_utf16_lossy(&buf[..n]) == s.title {
        s.found = true;
        return FALSE;
    }
    TRUE
}

fn has_window(pid: u32, title: &str) -> bool {
    let mut s = Search {
        pid,
        title,
        found: false,
    };
    // returns Err when visit stops it early, which is the success case
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut s as *mut Search as isize)) };
    s.found
}

#[test]
#[ignore = "foreground: run with uv run tools/itest.py"]
fn control_window_opens() {
    require_approval();

    let child = KillOnDrop(
        Command::new(WINMCP)
            .arg("ui")
            .spawn()
            .expect("failed to start winmcp ui"),
    );
    let pid = child.0.id();

    let deadline = Instant::now() + Duration::from_secs(10);
    while !has_window(pid, "WinMCP") {
        assert!(
            Instant::now() < deadline,
            "no visible window titled WinMCP after 10 s"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
