use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Rect;

/// One top-level window, as the window list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WindowInfo {
    /// The HWND in hex, such as `0x1a2b3c`. Pass it as `window` to `capture`.
    pub id: String,
    pub pid: u32,
    pub image_path: PathBuf,
    pub class: String,
    pub title: String,
    /// The visible frame, without the invisible resize border.
    pub rect: Rect,
    /// 0 is the window in front.
    pub z: u32,
    pub dpi: u32,
    pub minimized: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trip() {
        let w = WindowInfo {
            id: "0x1a2b".into(),
            pid: 4242,
            image_path: r"C:\Windows\System32\notepad.exe".into(),
            class: "Notepad".into(),
            title: "Untitled - Notepad".into(),
            rect: Rect {
                x: 10,
                y: 20,
                width: 800,
                height: 600,
            },
            z: 0,
            dpi: 144,
            minimized: false,
        };
        let v = json!(w);
        assert_eq!(v["id"], "0x1a2b");
        assert_eq!(v["rect"]["width"], 800);
        let back: WindowInfo = serde_json::from_value(v).unwrap();
        assert_eq!(back, w);
    }
}
