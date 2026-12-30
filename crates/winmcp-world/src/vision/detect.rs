//! The box detector: OmniParser's icon_detect_v3, a YOLOv9-E model that
//! finds interactable regions, with or without text.
//!
//! tools/export_detector.py puts the model card's decode in the graph, so the
//! model returns `[N, 5]` rows of x1, y1, x2, y2, score in input pixels. Its
//! input size varies: the image fits in the 1280 square, and is padded only to
//! the next multiple of 32, so a small patch runs fast.

use image::imageops::{self, FilterType};
use image::{Rgb, RgbImage};
use ort::value::Tensor;
use winmcp_core::Rect;

use super::models::{Engine, VisionError};
use super::ocr::rect_from_corners;

/// The longest input edge, from the model card.
pub const SIDE: u32 = 1280;
/// The model's largest stride: input sides must be multiples of it.
const STRIDE: u32 = 32;
/// From the model card: much higher and real icons and toolbar buttons drop.
const MIN_SCORE: f32 = 0.05;
const IOU: f64 = 0.45;
const PAD: u8 = 114;

/// One interactable region, in image pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub rect: Rect,
    pub score: f32,
}

/// `max_scale` caps how far the image may grow to fill the square.
pub fn detect(engine: &Engine, img: &RgbImage, max_scale: f32) -> Result<Vec<Region>, VisionError> {
    let (input, scale, (w, h)) = letterbox(img, max_scale);
    let tensor = Tensor::from_array(([1usize, 3, h as usize, w as usize], input))
        .map_err(|e| VisionError::Run(format!("detector input: {e}")))?;

    let mut session = engine.detector.lock().unwrap_or_else(|e| e.into_inner());
    let outputs = session
        .run(ort::inputs!["image" => tensor])
        .map_err(|e| VisionError::Run(format!("detector: {e}")))?;
    let (shape, rows) = outputs["boxes"]
        .try_extract_tensor::<f32>()
        .map_err(|e| VisionError::Run(format!("detector output: {e}")))?;
    if shape.len() != 2 || shape[1] != 5 {
        return Err(VisionError::Run(format!(
            "detector output has shape {shape:?}, not [N, 5]. Run tools/export_detector.py again"
        )));
    }
    Ok(decode(rows, scale, img.width(), img.height()))
}

/// The image shrunk or grown to fit the square, pasted at the top left on
/// grey padded to multiples of 32, as CHW RGB floats in 0..1. Also returns
/// the resize factor and the input's width and height.
pub fn letterbox(img: &RgbImage, max_scale: f32) -> (Vec<f32>, f32, (u32, u32)) {
    let scale = (SIDE as f32 / img.width() as f32)
        .min(SIDE as f32 / img.height() as f32)
        .min(max_scale);
    let w = ((img.width() as f32 * scale).round() as u32).clamp(1, SIDE);
    let h = ((img.height() as f32 * scale).round() as u32).clamp(1, SIDE);
    let resized = imageops::resize(img, w, h, FilterType::Triangle);
    let (cw, ch) = (w.next_multiple_of(STRIDE), h.next_multiple_of(STRIDE));
    let mut canvas = RgbImage::from_pixel(cw, ch, Rgb([PAD; 3]));
    imageops::replace(&mut canvas, &resized, 0, 0);

    let plane = (cw * ch) as usize;
    let mut out = vec![0f32; 3 * plane];
    for (i, px) in canvas.pixels().enumerate() {
        for c in 0..3 {
            out[c * plane + i] = px.0[c] as f32 / 255.0;
        }
    }
    (out, scale, (cw, ch))
}

/// Keeps the confident rows, drops overlaps, and maps the boxes back to the
/// image, clamped to its edges. Strongest first.
pub fn decode(rows: &[f32], scale: f32, width: u32, height: u32) -> Vec<Region> {
    let mut boxes = Vec::new();
    let mut scores = Vec::new();
    for row in rows.as_chunks::<5>().0 {
        if row[4] >= MIN_SCORE {
            boxes.extend_from_slice(&row[..4]);
            scores.push(row[4] as f64);
        }
    }
    let keep = powerboxesrs::nms::nms_slice(&boxes, &scores, IOU, MIN_SCORE as f64);
    keep.into_iter()
        .filter_map(|i| {
            let b = &boxes[i * 4..i * 4 + 4];
            let clamp = |v: f32, max: u32| (v / scale).clamp(0.0, max as f32);
            let rect = rect_from_corners(
                clamp(b[0], width),
                clamp(b[1], height),
                clamp(b[2], width),
                clamp(b[3], height),
            )?;
            Some(Region {
                rect,
                score: scores[i] as f32,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letterbox_keeps_the_aspect_and_pads_grey() {
        let img = RgbImage::from_pixel(640, 310, Rgb([255, 0, 0]));
        let (data, scale, (w, h)) = letterbox(&img, f32::INFINITY);
        assert_eq!(scale, 2.0);
        // 1280 x 620, padded down to the next multiple of 32
        assert_eq!((w, h), (1280, 640));
        let plane = (w * h) as usize;
        assert_eq!(data.len(), 3 * plane);
        // top left is the image: red
        assert_eq!((data[0], data[plane], data[2 * plane]), (1.0, 0.0, 0.0));
        // below the 620 high image is the grey pad
        let below = (630 * w) as usize;
        assert!((data[below] - PAD as f32 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn a_patch_stays_small() {
        // a 64 px patch of a frame that was shrunk to half
        let img = RgbImage::new(64, 64);
        let (_, scale, size) = letterbox(&img, 0.5);
        assert_eq!(scale, 0.5);
        assert_eq!(size, (32, 32));
    }

    #[test]
    fn decode_filters_suppresses_and_rescales() {
        #[rustfmt::skip]
        let rows = [
            10.0, 10.0, 50.0, 30.0, 0.9,  // kept
            12.0, 10.0, 52.0, 30.0, 0.8,  // overlaps the first: dropped
            100.0, 100.0, 140.0, 120.0, 0.3, // kept
            0.0, 0.0, 5.0, 5.0, 0.01,     // too weak
            -20.0, 1200.0, 30.0, 1300.0, 0.5, // clamped to the image
        ];
        let regions = decode(&rows, 2.0, 600, 620);
        assert_eq!(regions.len(), 3, "{regions:?}");
        assert_eq!(
            regions[0].rect,
            Rect {
                x: 5,
                y: 5,
                width: 20,
                height: 10
            }
        );
        assert_eq!(regions[0].score, 0.9);
        assert_eq!(
            regions[1].rect,
            Rect {
                x: 0,
                y: 600,
                width: 15,
                height: 20
            }
        );
        assert_eq!(regions[2].rect.x, 50);
    }
}
