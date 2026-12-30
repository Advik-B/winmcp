//! The control window opens, and capture sees a covered window.

use std::process::Command;
use std::time::{Duration, Instant};

use crate::support::testwin::{Controls, GREEN, MAGENTA, TestWindow};
use crate::support::{KillOnDrop, WINMCP, inspector, require_approval};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;
use windows::Win32::Foundation::{FALSE, HWND, LPARAM, TRUE};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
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

/// The image and the JSON blocks of one capture call.
struct Capture {
    image: Option<image::RgbaImage>,
    json: Vec<Value>,
}

fn capture(window: &str, mode: &str) -> Capture {
    let run = inspector(&[
        "--method",
        "tools/call",
        "--tool-name",
        "capture",
        "--tool-arg",
        &format!("window={window}"),
        "--tool-arg",
        &format!("mode={mode}"),
    ]);
    assert_eq!(run.code, 0, "{}", run.context());
    let mut out = Capture {
        image: None,
        json: Vec::new(),
    };
    for block in run.out["result"]["content"].as_array().expect("no content") {
        match block["type"].as_str() {
            Some("image") => {
                assert_eq!(block["mimeType"], "image/png");
                let png = STANDARD
                    .decode(block["data"].as_str().unwrap())
                    .expect("image is not base64");
                let img = image::load_from_memory(&png).expect("image is not a PNG");
                out.image = Some(img.to_rgba8());
            }
            Some("text") => {
                if let Ok(v) = serde_json::from_str(block["text"].as_str().unwrap()) {
                    out.json.push(v);
                }
            }
            other => panic!("unexpected block type {other:?}"),
        }
    }
    out
}

fn list() -> Vec<Value> {
    let run = inspector(&["--method", "tools/call", "--tool-name", "capture"]);
    assert_eq!(run.code, 0, "{}", run.context());
    let text = run.out["result"]["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}

fn rgb_at_centre(img: &image::RgbaImage) -> [u8; 3] {
    let p = img.get_pixel(img.width() / 2, img.height() / 2).0;
    [p[0], p[1], p[2]]
}

fn inside(inner: &Value, outer: &Value) -> bool {
    let n = |v: &Value, k: &str| v[k].as_i64().unwrap();
    n(inner, "x") >= n(outer, "x")
        && n(inner, "y") >= n(outer, "y")
        && n(inner, "x") + n(inner, "width") <= n(outer, "x") + n(outer, "width")
        && n(inner, "y") + n(inner, "height") <= n(outer, "y") + n(outer, "height")
}

#[test]
#[ignore = "foreground: run with uv run tools/itest.py"]
fn capture_own_test_window() {
    require_approval();
    // same as winmcp.exe, so both sides count in physical pixels
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    let title = format!("WinMCP capture test {}", std::process::id());
    let target = TestWindow::open(
        &title,
        MAGENTA,
        Controls {
            button: true,
            ..Controls::NONE
        },
    );
    // let DWM compose the first frame
    std::thread::sleep(Duration::from_millis(300));

    // frame: the right size, and the window's own colour
    let shot = capture(&target.id(), "frame");
    let img = shot.image.expect("no image");
    let info = &shot.json[0];
    assert_eq!(info["window"]["title"], title.as_str());
    let scale = info["scale"].as_f64().unwrap();
    let want_w = info["window"]["rect"]["width"].as_f64().unwrap() * scale;
    assert!(
        (img.width() as f64 - want_w).abs() <= 2.0,
        "image is {} wide, window times scale is {want_w}",
        img.width()
    );
    assert_eq!(info["width"], img.width());
    assert_eq!(rgb_at_centre(&img), MAGENTA);

    // elements: the button is there, inside the window
    let map = &capture(&target.id(), "elements").json[0];
    let window_rect = &map["window"]["rect"];
    let button = map["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["role"] == "button" && e["name"] == "Press me")
        .unwrap_or_else(|| panic!("no Press me button in {map}"));
    assert_eq!(button["source"], "uia");
    assert!(
        inside(&button["rect"], window_rect),
        "{button} not in {window_rect}"
    );

    // annotated: both, with the same window
    let both = capture(&target.id(), "annotated");
    assert!(both.image.is_some(), "annotated has no image");
    assert_eq!(both.json.len(), 2, "annotated wants frame info and a map");
    assert_eq!(both.json[0]["window"]["id"], both.json[1]["window"]["id"]);

    // covered: another window on top, and the frame still shows the target
    let cover = TestWindow::open(&format!("{title} cover"), GREEN, Controls::NONE);
    cover.raise();
    std::thread::sleep(Duration::from_millis(300));
    let z = |id: String| {
        list()
            .iter()
            .find(|w| w["id"] == id.as_str())
            .map(|w| w["z"].as_u64().unwrap())
            .unwrap_or_else(|| panic!("{id} is not in the window list"))
    };
    assert!(z(cover.id()) < z(target.id()), "the cover is not in front");
    let img = capture(&target.id(), "frame").image.expect("no image");
    assert_eq!(rgb_at_centre(&img), MAGENTA, "the frame shows the cover");
}
