//! Tier-1 actions on a test window, through an in-process server.

use std::sync::atomic::Ordering;

use serde_json::json;

use crate::eventually;
use crate::support::inproc::{InProc, element};
use crate::support::require_approval;
use crate::support::testwin::{CLICKS, Controls, MAGENTA, TestWindow};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "foreground: run with uv run tools/itest.py"]
async fn act_drives_the_test_window() {
    require_approval();
    let server = InProc::start().await;
    let win = TestWindow::open("WinMCP act test", MAGENTA, Controls::ALL);

    let map = server
        .call("capture", json!({ "window": win.id(), "mode": "elements" }))
        .await;
    assert!(!map.error, "{}", map.text());
    let map = map.json();
    let button = element(&map, "button", Some("Press me"));
    let checkbox = element(&map, "checkbox", Some("Tick me"));
    let edit = element(&map, "edit", None);
    let act = |element: &str, action: &str, value: Option<&str>| {
        let mut args = json!({ "window": win.id(), "element": element, "action": action });
        if let Some(v) = value {
            args["value"] = v.into();
        }
        server.call("act", args)
    };

    let before = CLICKS.load(Ordering::SeqCst);
    let r = act(&button, "invoke", None).await;
    assert!(!r.error, "{}", r.text());
    eventually(5, "the button press", || {
        CLICKS.load(Ordering::SeqCst) > before
    });

    let r = act(&edit, "set_value", Some("hello from WinMCP")).await;
    assert!(!r.error, "{}", r.text());
    assert_eq!(win.edit_text(), "hello from WinMCP");

    let r = act(&checkbox, "toggle", None).await;
    assert!(!r.error, "{}", r.text());
    assert!(r.text().contains("now on"), "{}", r.text());
    assert!(win.checked());

    // the first act granted the window and put a shield on it
    assert_eq!(server.broker.capabilities.len(), 1);
    assert!(server.broker.is_controlled(win.hwnd));
    eventually(5, "a shield", || {
        server.shields.shield_of(win.hwnd).is_some()
    });

    // a stale id says to capture again
    let r = act("e999", "invoke", None).await;
    assert!(
        r.error && r.text().contains("Capture again"),
        "{}",
        r.text()
    );
}
