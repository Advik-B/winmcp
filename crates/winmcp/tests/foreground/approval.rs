//! The real approval prompt, end to end: winmcp.exe as a child process, and
//! the person clicks Allow.

use std::sync::atomic::Ordering;
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::transport::TokioChildProcess;
use rmcp::transport::child_process::process_wrap::tokio::CommandWrap;
use serde_json::json;

use crate::eventually;
use crate::support::inproc::{Client, call, element};
use crate::support::testwin::{CLICKS, Controls, MAGENTA, TestWindow};
use crate::support::{WINMCP, require_approval};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "foreground: run with uv run tools/itest.py"]
async fn act_after_real_approval() {
    require_approval();
    let win = TestWindow::open(
        "WinMCP approval test",
        MAGENTA,
        Controls {
            button: true,
            ..Controls::NONE
        },
    );
    // one session for both calls: the element ids live in the server
    let transport =
        TokioChildProcess::new(CommandWrap::with_new(WINMCP, |_| {})).expect("no winmcp.exe");
    let client = Client.serve(transport).await.expect("no MCP session");

    let map = call(
        &client,
        "capture",
        json!({ "window": win.id(), "mode": "elements" }),
    )
    .await
    .json();
    let button = element(&map, "button", Some("Press me"));

    let before = CLICKS.load(Ordering::SeqCst);
    // the person has 60 s to click Allow in the prompt
    let r = tokio::time::timeout(
        Duration::from_secs(75),
        call(
            &client,
            "act",
            json!({ "window": win.id(), "element": button, "action": "invoke" }),
        ),
    )
    .await
    .expect("act never answered");
    assert!(!r.error, "did you click Allow? {}", r.text());
    eventually(5, "the button press", || {
        CLICKS.load(Ordering::SeqCst) > before
    });

    let _ = client.cancel().await;
}
