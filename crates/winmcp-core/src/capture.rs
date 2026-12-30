use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What a `capture` call returns. See "Capture modes" in the whitepaper.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CaptureMode {
    /// One image of the window.
    Frame,
    /// The element map: a list of elements Claude can act on.
    #[default]
    Elements,
    /// A frame and the element map from the same instant, with shared ids.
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
    pub id: String,
    pub role: String,
    pub name: String,
    pub rect: Rect,
    pub source: Source,
    /// Set for vision elements only, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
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
}
