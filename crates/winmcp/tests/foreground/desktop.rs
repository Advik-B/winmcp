//! The desktop demo on the real desktop: move an icon and set a wallpaper,
//! then undo each, through an in-process server that allows everything.
//!
//! These change the person's real icons and wallpaper for a moment. Each test
//! undoes its own change, by its change id, and checks that the old state is
//! back.

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::support::inproc::{InProc, Reply};
use crate::support::require_approval;

/// The change id from a reply such as "... change `u7`.".
fn change_id(reply: &Reply) -> String {
    let text = reply.text();
    let start = text
        .find("change `")
        .unwrap_or_else(|| panic!("no change id in: {text}"))
        + "change `".len();
    text[start..].split('`').next().unwrap().to_owned()
}

async fn scene(server: &InProc) -> Value {
    let r = server.call("desktop", json!({})).await;
    assert!(!r.error, "{}", r.text());
    r.json()
}

fn icon<'a>(scene: &'a Value, name: &str) -> &'a Value {
    scene["icons"]["icons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == name)
        .unwrap_or_else(|| panic!("no icon {name}"))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "foreground: run with uv run tools/itest.py"]
async fn move_an_icon_and_undo() {
    require_approval();
    let server = InProc::start().await;
    let before = scene(&server).await;
    let layout = &before["icons"];
    let first = layout["icons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["cell"].is_object())
        .expect("this test needs at least one desktop icon on a monitor");
    let name = first["name"].as_str().unwrap().to_owned();
    let monitor = first["cell"]["monitor"].as_u64().unwrap();

    // a free cell on the same monitor, from the bottom-right
    let taken: HashSet<(i64, i64)> = layout["icons"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["cell"]["monitor"].as_u64() == Some(monitor))
        .map(|i| {
            (
                i["cell"]["column"].as_i64().unwrap(),
                i["cell"]["row"].as_i64().unwrap(),
            )
        })
        .collect();
    let m = &before["monitors"][monitor as usize];
    let columns = (m["work_area"]["width"].as_i64().unwrap()
        - layout["margin"]["width"].as_i64().unwrap())
        / layout["cell"]["width"].as_i64().unwrap();
    let rows = (m["work_area"]["height"].as_i64().unwrap()
        - layout["margin"]["height"].as_i64().unwrap())
        / layout["cell"]["height"].as_i64().unwrap();
    let (column, row) = (0..columns)
        .rev()
        .flat_map(|c| (0..rows).rev().map(move |r| (c, r)))
        .find(|cell| !taken.contains(cell))
        .expect("no free grid cell");

    let moved = server
        .call(
            "arrange",
            json!({ "action": "move_icons", "moves": [{
                "icon": first["id"], "monitor": monitor, "column": column, "row": row
            }] }),
        )
        .await;
    assert!(!moved.error, "{}", moved.text());
    let id = change_id(&moved);

    let after = scene(&server).await;
    assert_eq!(
        icon(&after, &name)["cell"],
        json!({ "monitor": monitor, "column": column, "row": row }),
        "{}",
        moved.text()
    );
    assert_eq!(after["icons"]["auto_arrange"], false);
    assert_eq!(after["icons"]["snap_to_grid"], false);

    let undone = server
        .call("arrange", json!({ "action": "undo", "change": id }))
        .await;
    assert!(!undone.error, "{}", undone.text());
    let back = scene(&server).await;
    assert_eq!(icon(&back, &name)["rect"], first["rect"]);
    assert_eq!(back["icons"]["auto_arrange"], layout["auto_arrange"]);
    assert_eq!(back["icons"]["snap_to_grid"], layout["snap_to_grid"]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "foreground: run with uv run tools/itest.py"]
async fn set_a_wallpaper_and_undo() {
    require_approval();
    let server = InProc::start().await;
    let before = scene(&server).await;
    let old = before["monitors"][0]["wallpaper"].clone();

    let dir = std::env::temp_dir().join(format!("winmcp-wallpaper-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let image = dir.join("winmcp-test-wallpaper.png");
    image::RgbImage::from_pixel(64, 64, image::Rgb([30, 58, 95]))
        .save(&image)
        .unwrap();

    let set = server
        .call(
            "arrange",
            json!({ "action": "set_wallpaper",
                    "wallpapers": [{ "monitor": 0, "path": image }] }),
        )
        .await;
    assert!(!set.error, "{}", set.text());
    let id = change_id(&set);
    let after = scene(&server).await;
    assert_eq!(after["monitors"][0]["wallpaper"], json!(image));

    let undone = server
        .call("arrange", json!({ "action": "undo", "change": id }))
        .await;
    assert!(!undone.error, "{}", undone.text());
    let back = scene(&server).await;
    let now = &back["monitors"][0]["wallpaper"];
    match old.as_str() {
        // the original is gone: the undo shows the copy it kept
        Some(path) if !std::path::Path::new(path).is_file() => {
            let now = now.as_str().unwrap_or_default();
            assert!(
                now.contains(r"WinMCP\history\images"),
                "{now}: {}",
                undone.text()
            );
        }
        _ => assert_eq!(*now, old, "{}", undone.text()),
    }
    assert_eq!(back["wallpaper"], before["wallpaper"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "foreground: run with uv run tools/itest.py"]
async fn set_a_theme_and_undo() {
    require_approval();
    let server = InProc::start().await;
    let before = scene(&server).await["theme"].clone();
    let flip = if before["apps"] == "dark" {
        "light"
    } else {
        "dark"
    };
    let accent = if before["accent"] == "#c42b1c" {
        "#107c10"
    } else {
        "#c42b1c"
    };
    let title_bars = !before["accent_on_title_bars"].as_bool().unwrap();

    let set = server
        .call(
            "arrange",
            json!({ "action": "set_theme", "apps": flip, "accent": accent,
                    "accent_on_title_bars": title_bars }),
        )
        .await;
    assert!(!set.error, "{}", set.text());
    let first = change_id(&set);
    let after = scene(&server).await["theme"].clone();
    assert_eq!(after["apps"], flip);
    assert_eq!(after["system"], before["system"]);
    assert_eq!(after["accent"], accent);
    assert_eq!(after["automatic_accent"], false);
    assert_eq!(after["accent_on_title_bars"], title_bars);
    // long enough to see the change
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    let auto = server
        .call(
            "arrange",
            json!({ "action": "set_theme", "accent": "auto" }),
        )
        .await;
    assert!(!auto.error, "{}", auto.text());
    assert_eq!(scene(&server).await["theme"]["automatic_accent"], true);

    // both changes at once, newest first
    let undone = server
        .call("arrange", json!({ "action": "undo", "change": first }))
        .await;
    assert!(!undone.error, "{}", undone.text());
    assert_eq!(scene(&server).await["theme"], before, "{}", undone.text());
}
