//! PaddleOCR text runs, through oar-ocr: the DB detector finds the lines and
//! the CTC recognizer reads them.

use image::RgbImage;
use winmcp_core::Rect;

use super::models::{Engine, VisionError};

/// One line of text, in image pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub rect: Rect,
    pub text: String,
    /// The recognizer's confidence, from 0 to 1.
    pub score: f32,
}

/// Below this the recognizer is mostly guessing, and a wrong label misleads
/// Claude more than a missing one.
const MIN_SCORE: f32 = 0.5;

pub fn read(engine: &Engine, img: RgbImage) -> Result<Vec<TextRun>, VisionError> {
    let ocr = engine.ocr.lock().unwrap_or_else(|e| e.into_inner());
    let pages = ocr
        .predict_owned(vec![img])
        .map_err(|e| VisionError::Run(format!("OCR: {e}")))?;
    let Some(page) = pages.into_iter().next() else {
        return Ok(Vec::new());
    };
    Ok(page
        .text_regions
        .iter()
        .filter_map(|region| {
            let text = region.text.as_deref()?.trim();
            let score = region.confidence.unwrap_or(0.0);
            if text.is_empty() || score < MIN_SCORE {
                return None;
            }
            let (x1, y1, x2, y2) = region.bounding_box.aabb();
            Some(TextRun {
                rect: rect_from_corners(x1, y1, x2, y2)?,
                text: text.to_owned(),
                score,
            })
        })
        .collect())
}

/// The smallest whole-pixel rect around the corners, or None if it is empty.
pub fn rect_from_corners(x1: f32, y1: f32, x2: f32, y2: f32) -> Option<Rect> {
    let (left, top) = (x1.floor() as i32, y1.floor() as i32);
    let (right, bottom) = (x2.ceil() as i32, y2.ceil() as i32);
    (right > left && bottom > top).then_some(Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_round_outwards() {
        let r = rect_from_corners(1.5, 2.2, 10.1, 7.9).unwrap();
        assert_eq!(
            r,
            Rect {
                x: 1,
                y: 2,
                width: 10,
                height: 6
            }
        );
        assert!(rect_from_corners(5.0, 5.0, 5.0, 9.0).is_none());
    }
}
