//! The shield over a granted test window: where it sits, how it follows, and
//! what a click on it does.

use serde_json::json;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GetWindow, GetWindowRect, IsWindowVisible, PostMessageW, WM_LBUTTONDOWN,
};

use crate::eventually;
use crate::support::inproc::{InProc, element};
use crate::support::require_approval;
use crate::support::testwin::{Controls, GREEN, MAGENTA, TestWindow};

/// Grants `win` by pressing its button, and returns its shield.
async fn shielded(server: &InProc, win: &TestWindow) -> HWND {
    let map = server
        .call("capture", json!({ "window": win.id(), "mode": "elements" }))
        .await
        .json();
    let button = element(&map, "button", Some("Press me"));
    let r = server
        .call(
            "act",
            json!({ "window": win.id(), "element": button, "action": "invoke" }),
        )
        .await;
    assert!(!r.error, "{}", r.text());
    let mut shield = None;
    eventually(5, "a shield", || {
        shield = server.shields.shield_of(win.hwnd);
        shield.is_some()
    });
    HWND(shield.unwrap() as *mut _)
}

fn above(h: HWND) -> Option<HWND> {
    unsafe { GetWindow(h, GW_HWNDPREV) }.ok()
}

fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h) }.as_bool()
}

/// The shield covers the target's visible frame, the DWM bounds without the
/// invisible resize border.
fn on_target(shield: HWND, target: HWND) -> bool {
    let mut r = RECT::default();
    let mut f = RECT::default();
    unsafe {
        let _ = GetWindowRect(shield, &mut r);
        let ok = DwmGetWindowAttribute(
            target,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut f as *mut RECT as *mut _,
            size_of::<RECT>() as u32,
        );
        ok.is_ok() && r == f
    }
}

fn button() -> Controls {
    Controls {
        button: true,
        ..Controls::NONE
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "foreground: run with uv run tools/itest.py"]
async fn shield_tracks_its_target() {
    require_approval();
    let server = InProc::start().await;
    let win = TestWindow::open("WinMCP shield test", MAGENTA, button());
    let target = win.handle();
    let shield = shielded(&server, &win).await;

    eventually(5, "the shield on the target", || {
        visible(shield) && on_target(shield, target)
    });
    eventually(5, "the shield directly above the target", || {
        above(target) == Some(shield)
    });

    win.move_to(320, 260);
    eventually(5, "the shield to follow a move", || {
        on_target(shield, target)
    });

    // another window on top covers the shield too
    let cover = TestWindow::open("WinMCP shield test cover", GREEN, Controls::NONE);
    cover.raise();
    eventually(5, "cover, shield, target from the top", || {
        above(target) == Some(shield) && above(shield) == Some(cover.handle())
    });

    // the target back on top takes its shield with it
    win.raise();
    eventually(5, "the shield back above the raised target", || {
        above(target) == Some(shield)
    });

    win.minimize();
    eventually(5, "the shield hidden while minimized", || !visible(shield));
    win.restore();
    eventually(5, "the shield back after restore", || {
        visible(shield) && on_target(shield, target) && above(target) == Some(shield)
    });
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "foreground: run with uv run tools/itest.py"]
async fn shield_click_pauses() {
    require_approval();
    let server = InProc::start().await;
    let win = TestWindow::open("WinMCP shield click test", MAGENTA, button());
    let shield = shielded(&server, &win).await;
    eventually(5, "a visible shield", || visible(shield));

    let _ = unsafe { PostMessageW(Some(shield), WM_LBUTTONDOWN, WPARAM(0), LPARAM(0)) };
    eventually(5, "the pause", || server.broker.is_paused());
    eventually(5, "the shield to hide", || !visible(shield));
    // the grant stays for a resume, but Claude is frozen
    assert_eq!(server.broker.capabilities.len(), 1);
    let map = server
        .call("capture", json!({ "window": win.id(), "mode": "elements" }))
        .await
        .json();
    let button = element(&map, "button", Some("Press me"));
    let r = server
        .call(
            "act",
            json!({ "window": win.id(), "element": button, "action": "invoke" }),
        )
        .await;
    assert!(r.error && r.text().contains("paused"), "{}", r.text());

    server.broker.resume();
    eventually(5, "the shield back after resume", || visible(shield));
}
