use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::WindowInfo;

/// What a `capture` call returns. See "Capture modes" in the whitepaper.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CaptureMode {
    /// One image of the window.
    Frame,
    /// The element map: a list of elements Claude can act on.
    #[default]
    Elements,
    /// A frame and the element map from the same instant. Each element's box
    /// and id are drawn on the frame.
    Annotated,
}

/// The sense an element came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Uia,
    Com,
    /// A guess from OCR and box detection. Always carries a confidence.
    Vision,
}

/// A rectangle in physical screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// One entry of an element map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Element {
    /// `e7` for UIA, `c3` for COM and `v12` for vision. An id holds until the
    /// next capture of the same window.
    pub id: String,
    pub role: String,
    pub name: String,
    pub rect: Rect,
    pub source: Source,
    /// Set for vision elements only, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

/// What `capture` returns in `elements` mode, and next to the frame in
/// `annotated` mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ElementMap {
    pub window: WindowInfo,
    pub elements: Vec<Element>,
    /// True when the map hit the element limit and lost the rest.
    #[serde(default)]
    pub truncated: bool,
}

/// What comes with a frame image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameInfo {
    pub window: WindowInfo,
    /// Image size in pixels.
    pub width: u32,
    pub height: u32,
    /// Image pixels per screen pixel. A point at screen (x, y) is at
    /// ((x - window.rect.x) * scale, (y - window.rect.y) * scale) in the image.
    pub scale: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mode_wire_names() {
        assert_eq!(json!(CaptureMode::Frame), json!("frame"));
        assert_eq!(json!(CaptureMode::Elements), json!("elements"));
        assert_eq!(json!(CaptureMode::Annotated), json!("annotated"));
        assert_eq!(CaptureMode::default(), CaptureMode::Elements);
    }

    #[test]
    fn source_wire_names() {
        assert_eq!(json!(Source::Uia), json!("uia"));
        assert_eq!(json!(Source::Com), json!("com"));
        assert_eq!(json!(Source::Vision), json!("vision"));
    }

    #[test]
    fn element_round_trip() {
        let el = Element {
            id: "e1".into(),
            role: "button".into(),
            name: "Save".into(),
            rect: Rect {
                x: 10,
                y: 20,
                width: 80,
                height: 24,
            },
            source: Source::Vision,
            confidence: Some(0.9),
        };
        let back: Element = serde_json::from_value(json!(el)).unwrap();
        assert_eq!(back, el);
    }

    #[test]
    fn uia_element_has_no_confidence_field() {
        let el = Element {
            id: "e2".into(),
            role: "edit".into(),
            name: "Text editor".into(),
            rect: Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            source: Source::Uia,
            confidence: None,
        };
        assert!(json!(el).get("confidence").is_none());
    }

    #[test]
    fn element_map_reads_without_truncated() {
        let v = json!({
            "window": {
                "id": "0x10", "pid": 1, "image_path": "x.exe", "class": "X",
                "title": "", "rect": { "x": 0, "y": 0, "width": 1, "height": 1 },
                "z": 0, "dpi": 96, "minimized": false
            },
            "elements": []
        });
        let map: ElementMap = serde_json::from_value(v).unwrap();
        assert!(!map.truncated);
    }
}
