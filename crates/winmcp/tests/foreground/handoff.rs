//! Esc and Win+Shift+Esc, sent as real key presses. These take the
//! foreground: the test window comes to the front.

use std::sync::atomic::Ordering;

use serde_json::json;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_LWIN, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use crate::eventually;
use crate::support::inproc::{InProc, element};
use crate::support::require_approval;
use crate::support::testwin::{Controls, MAGENTA, TestWindow, send_keys};

async fn granted(server: &InProc, title: &str) -> TestWindow {
    let win = TestWindow::open(
        title,
        MAGENTA,
        Controls {
            button: true,
            ..Controls::NONE
        },
    );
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
    eventually(5, "a shield", || {
        server.shields.shield_of(win.hwnd).is_some()
    });
    win
}

fn to_front(win: &TestWindow) {
    win.bring_to_front();
    eventually(5, "the test window in front", || {
        unsafe { GetForegroundWindow() }.0 as isize == win.hwnd
    });
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "foreground: run with uv run tools/itest.py"]
async fn esc_pauses_then_double_esc_aborts() {
    require_approval();
    let server = InProc::start().await;
    let win = granted(&server, "WinMCP Esc test").await;
    to_front(&win);

    send_keys(&[(VK_ESCAPE, true), (VK_ESCAPE, false)]);
    eventually(5, "Esc to pause", || server.broker.is_paused());
    assert_eq!(
        server.broker.capabilities.len(),
        1,
        "a pause keeps the grant"
    );

    server.broker.resume();
    to_front(&win);
    send_keys(&[
        (VK_ESCAPE, true),
        (VK_ESCAPE, false),
        (VK_ESCAPE, true),
        (VK_ESCAPE, false),
    ]);
    eventually(5, "a double Esc to abort", || {
        server.broker.capabilities.is_empty() && !server.broker.is_paused()
    });
    eventually(5, "the shield gone", || {
        server.shields.shield_of(win.hwnd).is_none()
    });
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "foreground: run with uv run tools/itest.py"]
async fn kill_switch_aborts() {
    require_approval();
    let server = InProc::start().await;
    assert!(
        server.broker.kill_switch_ready.load(Ordering::SeqCst),
        "Win+Shift+Esc is taken. Is another WinMCP running? Stop it and run again."
    );
    let win = granted(&server, "WinMCP kill switch test").await;

    send_keys(&[
        (VK_LWIN, true),
        (VK_SHIFT, true),
        (VK_ESCAPE, true),
        (VK_ESCAPE, false),
        (VK_SHIFT, false),
        (VK_LWIN, false),
    ]);
    eventually(5, "the kill switch to revoke", || {
        server.broker.capabilities.is_empty()
    });
    eventually(5, "the shield gone", || {
        server.shields.shield_of(win.hwnd).is_none()
    });
}
