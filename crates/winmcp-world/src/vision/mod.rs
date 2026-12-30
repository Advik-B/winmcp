//! The vision map for apps with no structure: PaddleOCR and box detection
//! through ONNX Runtime, in process. See "The vision map for apps with no
//! structure" in the whitepaper.
//!
//! The map is a guess, so every element carries a confidence. A cache in
//! memory and on disk keeps the cost near zero after the first look at an
//! app layout.

mod cache;
mod detect;
mod join;
mod models;
mod ocr;
mod redact;
mod store;

pub use models::VisionError;

use image::{DynamicImage, RgbImage, RgbaImage};
use winmcp_core::{Element, WindowInfo};

/// The vision elements of `window`, read from `frame`, numbered `v1…` in
/// reading order, with rects in screen pixels.
pub fn vision_map(window: &WindowInfo, frame: &RgbaImage) -> Result<Vec<Element>, VisionError> {
    let rgb = DynamicImage::ImageRgba8(frame.clone()).to_rgb8();
    let key = cache::Key::new(window, &rgb);
    let dir = store::default_dir();
    let prior = cache::get(&key).or_else(|| dir.as_deref().and_then(|d| store::load(d, &key)));

    let (cached, changed) = match cache::update(prior, &rgb, &mut run)? {
        cache::Outcome::Same(prior) => (prior, false),
        cache::Outcome::New(elements) => (
            cache::Cached {
                frame: rgb,
                elements,
            },
            true,
        ),
    };
    // an unchanged map is on disk already, and a PNG write is not free
    if changed
        && let Some(dir) = &dir
        && let Err(e) = store::save(dir, &key, &cached)
    {
        tracing::warn!("could not save the vision map: {e}");
    }
    let elements = cached.elements.clone();
    cache::put(key, cached);
    Ok(join::number(elements, window.rect.x, window.rect.y))
}

/// Both models on one image. The models load on the first call.
fn run(img: &RgbImage, max_scale: f32) -> Result<Vec<Element>, VisionError> {
    let engine = models::engine()?;
    let texts = ocr::read(&engine, img.clone())?;
    let regions = detect::detect(&engine, img, max_scale)?;
    Ok(join::join(&texts, &regions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ab_glyph::{FontVec, PxScale};
    use image::Rgba;
    use std::path::PathBuf;
    use winmcp_core::Rect;

    fn font() -> FontVec {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        let bytes = std::fs::read(PathBuf::from(windir).join(r"Fonts\segoeui.ttf"))
            .expect("Segoe UI is missing");
        FontVec::try_from_vec(bytes).unwrap()
    }

    fn window(width: i32, height: i32) -> WindowInfo {
        WindowInfo {
            id: "0x1".into(),
            pid: 1,
            image_path: format!(r"C:\test\vision-{}.exe", std::process::id()).into(),
            class: "VisionTest".into(),
            title: String::new(),
            rect: Rect {
                x: 100,
                y: 200,
                width,
                height,
            },
            z: 0,
            dpi: 96,
            minimized: false,
        }
    }

    /// Runs the real models, so it needs `uv run tools/fetch.py` and
    /// `uv run tools/export_detector.py`.
    #[test]
    fn reads_drawn_text() {
        let mut img = RgbaImage::from_pixel(640, 200, Rgba([255, 255, 255, 255]));
        imageproc::drawing::draw_text_mut(
            &mut img,
            Rgba([0, 0, 0, 255]),
            40,
            60,
            PxScale::from(48.0),
            &font(),
            "Hello WinMCP",
        );
        let map = vision_map(&window(640, 200), &img).unwrap_or_else(|e| panic!("{e}"));
        let hello = map
            .iter()
            .find(|e| e.name.contains("Hello"))
            .unwrap_or_else(|| panic!("no Hello in {map:?}"));
        assert!(hello.name.contains("WinMCP"), "{hello:?}");
        assert_eq!(hello.id, "v1");
        // moved to the screen: the window is at (100, 200)
        assert!(hello.rect.x >= 100 && hello.rect.y >= 200, "{hello:?}");
        assert!(hello.confidence.unwrap() > 0.5);
    }
}
