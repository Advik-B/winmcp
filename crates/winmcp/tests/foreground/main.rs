//! Tests that act on the real desktop. They are ignored by default and need
//! approval: run them with `uv run tools/itest.py`.
//!
//! They only touch windows they open themselves. The handoff tests also take
//! the foreground and send real key presses.

#[path = "../support/mod.rs"]
mod support;

mod act;
mod approval;
mod capture;
mod desktop;
mod handoff;
mod shield;

use std::time::{Duration, Instant};

/// Polls `f` until it holds or `secs` pass. Shields and the handoff react to
/// events on other threads, so the tests wait for them.
pub fn eventually(secs: u64, what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Not a test: the others start the test binary again with only this, to
/// host a test window in another process. Alone it does nothing.
#[test]
#[ignore = "helper: the foreground tests start it to host their windows"]
fn window_host() {
    support::testwin::host();
}
