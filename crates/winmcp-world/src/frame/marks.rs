//! Numbered marks on the annotated frame: an orange box and the element id on
//! each element, so Claude can tie what it sees to what it can act on.

use std::path::PathBuf;
use std::sync::OnceLock;

use ab_glyph::{FontVec, PxScale};
use image::{Rgba, RgbaImage};
use imageproc::drawing::{draw_filled_rect_mut, draw_hollow_rect_mut, draw_text_mut, text_size};
use imageproc::rect::Rect as PxRect;
use winmcp_core::{Element, Rect};

pub const ORANGE: Rgba<u8> = Rgba([255, 112, 0, 255]);
const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);
/// Label height in image pixels: readable after Claude's own downsizing,
/// small enough not to hide the control.
const LABEL_PX: f32 = 13.0;
/// A box over this share of the window is a container, such as a pane. Its
/// mark would only hide the marks inside it.
const MAX_SHARE: f32 = 0.4;

/// Segoe UI from the Windows Fonts folder, so no font ships with WinMCP.
/// None if it is missing, and then the marks have boxes but no labels.
fn font() -> Option<&'static FontVec> {
    static FONT: OnceLock<Option<FontVec>> = OnceLock::new();
    FONT.get_or_init(|| {
        let windir = std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
        let bytes = std::fs::read(PathBuf::from(windir).join(r"Fonts\segoeuib.ttf")).ok()?;
        FontVec::try_from_vec(bytes).ok()
    })
    .as_ref()
}

/// Draws the marks on `img`, a frame of `window` shrunk by `scale`. Element
/// rects are in screen pixels. Returns how many elements got a mark.
pub fn annotate(img: &mut RgbaImage, elements: &[Element], window: Rect, scale: f32) -> usize {
    let window_area = window.width as f32 * window.height as f32;
    let mut marked = 0;
    for el in elements {
        let r = el.rect;
        if r.width as f32 * r.height as f32 > window_area * MAX_SHARE {
            continue;
        }
        let x = ((r.x - window.x) as f32 * scale).round() as i32;
        let y = ((r.y - window.y) as f32 * scale).round() as i32;
        let w = ((r.width as f32 * scale).round() as u32).max(1);
        let h = ((r.height as f32 * scale).round() as u32).max(1);
        if x >= img.width() as i32 || y >= img.height() as i32 || x + w as i32 <= 0 {
            continue;
        }
        draw_hollow_rect_mut(img, PxRect::at(x, y).of_size(w, h), ORANGE);
        if w > 2 && h > 2 {
            draw_hollow_rect_mut(img, PxRect::at(x + 1, y + 1).of_size(w - 2, h - 2), ORANGE);
        }
        if let Some(font) = font() {
            label(img, font, &el.id, x, y);
        }
        marked += 1;
    }
    marked
}

/// The id on an orange tag at the box's top left, above the box when there
/// is room, so the control itself stays visible.
fn label(img: &mut RgbaImage, font: &FontVec, id: &str, x: i32, y: i32) {
    let scale = PxScale::from(LABEL_PX);
    let (tw, th) = text_size(scale, font, id);
    let (pad, tag_h) = (2, th + 4);
    let tag_y = if y >= tag_h as i32 {
        y - tag_h as i32
    } else {
        y
    };
    let tag_x = x.max(0);
    draw_filled_rect_mut(
        img,
        PxRect::at(tag_x, tag_y).of_size(tw + 2 * pad, tag_h),
        ORANGE,
    );
    draw_text_mut(img, WHITE, tag_x + pad as i32, tag_y + 1, scale, font, id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use winmcp_core::Source;

    fn el(id: &str, x: i32, y: i32, width: i32, height: i32) -> Element {
        Element {
            id: id.into(),
            role: "button".into(),
            name: String::new(),
            rect: Rect {
                x,
                y,
                width,
                height,
            },
            source: Source::Uia,
            confidence: None,
        }
    }

    #[test]
    fn marks_the_box_and_skips_containers() {
        let window = Rect {
            x: 1000,
            y: 500,
            width: 400,
            height: 200,
        };
        let mut img = RgbaImage::from_pixel(200, 100, Rgba([255, 255, 255, 255]));
        let elements = [
            el("e1", 1000, 500, 400, 200), // the window itself
            el("e2", 1100, 560, 80, 40),   // a button, at (50, 30) after the half scale
        ];
        assert_eq!(annotate(&mut img, &elements, window, 0.5), 1);
        // the box's left edge is orange, the inside of the button is not
        assert_eq!(*img.get_pixel(50, 40), ORANGE);
        assert_eq!(*img.get_pixel(70, 40), Rgba([255, 255, 255, 255]));
        // the label tag sits above the box
        assert!((0..30).any(|y| *img.get_pixel(52, y) == ORANGE));
    }
}
