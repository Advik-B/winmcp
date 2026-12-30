use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Rect, Target};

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

impl WindowInfo {
    /// The HWND that `id` names, or None if `id` is not `0x` hex.
    pub fn hwnd(&self) -> Option<isize> {
        let hex = self.id.strip_prefix("0x")?;
        usize::from_str_radix(hex, 16)
            .ok()
            .filter(|n| *n != 0)
            .map(|n| n as isize)
    }

    /// What a grant on this window binds to.
    pub fn target(&self) -> Option<Target> {
        Some(Target {
            hwnd: self.hwnd()?,
            pid: self.pid,
            image_path: self.image_path.clone(),
            window_class: self.class.clone(),
        })
    }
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

        let t = w.target().unwrap();
        assert_eq!(t.hwnd, 0x1a2b);
        assert_eq!(t.window_class, "Notepad");
    }
}
