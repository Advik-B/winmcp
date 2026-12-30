//! The vision map cache: the last frame and map of each app layout, so a
//! capture re-maps only what changed. See "The server re-uses the map" in
//! the whitepaper.
//!
//! Elements here are in image pixels and carry no ids: [`super::join::number`]
//! adds both when the map goes out.

use std::path::PathBuf;
use std::sync::Mutex;

use image::{RgbImage, imageops};
use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::w;
use winmcp_core::{Element, Rect, WindowInfo};

use super::join::{area, intersection};
use super::models::VisionError;

/// A map holds for one layout only: one app, window class, size, DPI and
/// theme. A change to any of them is a new key.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Key {
    pub image_path: PathBuf,
    pub class: String,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub dark: bool,
}

impl Key {
    pub fn new(window: &WindowInfo, frame: &RgbImage) -> Self {
        Self {
            image_path: window.image_path.clone(),
            class: window.class.clone(),
            width: frame.width(),
            height: frame.height(),
            dpi: window.dpi,
            dark: apps_use_dark_theme(),
        }
    }
}

fn apps_use_dark_theme() -> bool {
    let mut value = 1u32;
    let mut size = size_of::<u32>() as u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    found.is_ok() && value == 0
}

/// One cached map: the frame it came from and its elements.
#[derive(Debug, Clone)]
pub struct Cached {
    pub frame: RgbImage,
    pub elements: Vec<Element>,
}

/// Claude rarely juggles more apps than this at once.
const KEEP: usize = 8;

static MEMORY: Mutex<Vec<(Key, Cached)>> = Mutex::new(Vec::new());

pub fn get(key: &Key) -> Option<Cached> {
    let memory = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
    memory
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, c)| c.clone())
}

pub fn put(key: Key, cached: Cached) {
    let mut memory = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
    memory.retain(|(k, _)| *k != key);
    if memory.len() == KEEP {
        memory.remove(0);
    }
    memory.push((key, cached));
}

/// The side of one diff tile, in pixels.
const TILE: u32 = 32;
/// A channel must move this much to count, so dithering and font smoothing
/// do not trigger a re-map.
const NOISE: u8 = 24;
/// Re-mapped regions grow by this much, so text cut at a tile edge is read
/// whole.
const PAD: i32 = 16;
/// Past this share of the frame, a full map is cheaper than many patches.
const FULL: f32 = 0.5;

/// The regions that differ between two frames of the same size, as the
/// bounding rects of groups of touching changed tiles.
pub fn changed(old: &RgbImage, new: &RgbImage) -> Vec<Rect> {
    let cols = new.width().div_ceil(TILE);
    let rows = new.height().div_ceil(TILE);
    let mut dirty = vec![false; (cols * rows) as usize];
    for (x, y, px) in new.enumerate_pixels() {
        let i = ((y / TILE) * cols + x / TILE) as usize;
        if dirty[i] {
            continue;
        }
        let was = old.get_pixel(x, y);
        if px.0.iter().zip(was.0).any(|(a, b)| a.abs_diff(b) > NOISE) {
            dirty[i] = true;
        }
    }

    // flood fill each group of touching tiles into one rect
    let mut seen = vec![false; dirty.len()];
    let mut out = Vec::new();
    for start in 0..dirty.len() {
        if !dirty[start] || seen[start] {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(i) = stack.pop() {
            let (cx, cy) = (i as u32 % cols, i as u32 / cols);
            (x0, y0, x1, y1) = (x0.min(cx), y0.min(cy), x1.max(cx), y1.max(cy));
            let mut visit = |nx: u32, ny: u32| {
                let j = (ny * cols + nx) as usize;
                if dirty[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if cx > 0 {
                visit(cx - 1, cy);
            }
            if cx + 1 < cols {
                visit(cx + 1, cy);
            }
            if cy > 0 {
                visit(cx, cy - 1);
            }
            if cy + 1 < rows {
                visit(cx, cy + 1);
            }
        }
        let right = ((x1 + 1) * TILE).min(new.width());
        let bottom = ((y1 + 1) * TILE).min(new.height());
        out.push(Rect {
            x: (x0 * TILE) as i32,
            y: (y0 * TILE) as i32,
            width: (right - x0 * TILE) as i32,
            height: (bottom - y0 * TILE) as i32,
        });
    }
    out
}

/// Runs the models on an image, and returns its elements in that image's
/// pixels. The f32 caps how far the detector may scale the image up, so a
/// small patch is seen at the same size as in the full frame.
pub type Run<'a> = dyn FnMut(&RgbImage, f32) -> Result<Vec<Element>, VisionError> + 'a;

/// What [`update`] found.
#[derive(Debug)]
pub enum Outcome {
    /// Nothing changed. The prior map stands, with the frame it came from, so
    /// a slow fade still adds up to a change later.
    Same(Cached),
    /// New elements for the new frame.
    New(Vec<Element>),
}

/// The elements of `frame`, reusing `prior` where the frame did not change.
pub fn update(
    prior: Option<Cached>,
    frame: &RgbImage,
    run: &mut Run,
) -> Result<Outcome, VisionError> {
    let Some(prior) = prior else {
        return run(frame, f32::INFINITY).map(Outcome::New);
    };
    let dirty = changed(&prior.frame, frame);
    if dirty.is_empty() {
        return Ok(Outcome::Same(prior));
    }
    let total = area(&Rect {
        x: 0,
        y: 0,
        width: frame.width() as i32,
        height: frame.height() as i32,
    });
    let changed_area: i64 = dirty.iter().map(area).sum();
    if changed_area as f32 > total as f32 * FULL {
        return run(frame, f32::INFINITY).map(Outcome::New);
    }

    // the scale the full frame got, so patches look the same to the detector
    let full_scale = super::detect::SIDE as f32 / frame.width().max(frame.height()).max(1) as f32;
    let mut elements = prior.elements;
    for rect in dirty {
        let rect = padded(rect, frame.width(), frame.height());
        elements.retain(|e| intersection(&e.rect, &rect).is_none());
        let patch = imageops::crop_imm(
            frame,
            rect.x as u32,
            rect.y as u32,
            rect.width as u32,
            rect.height as u32,
        )
        .to_image();
        for mut el in run(&patch, full_scale)? {
            el.rect.x += rect.x;
            el.rect.y += rect.y;
            elements.push(el);
        }
    }
    Ok(Outcome::New(elements))
}

fn padded(r: Rect, width: u32, height: u32) -> Rect {
    let x = (r.x - PAD).max(0);
    let y = (r.y - PAD).max(0);
    let right = (r.x + r.width + PAD).min(width as i32);
    let bottom = (r.y + r.height + PAD).min(height as i32);
    Rect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;
    use winmcp_core::Source;

    fn el(x: i32, y: i32, name: &str) -> Element {
        Element {
            id: String::new(),
            role: "text".into(),
            name: name.into(),
            rect: Rect {
                x,
                y,
                width: 20,
                height: 10,
            },
            source: Source::Vision,
            confidence: Some(0.9),
        }
    }

    fn new_elements(outcome: Outcome) -> Vec<Element> {
        match outcome {
            Outcome::New(elements) => elements,
            Outcome::Same(_) => panic!("expected a new map"),
        }
    }

    fn blank() -> RgbImage {
        RgbImage::from_pixel(320, 160, Rgb([255, 255, 255]))
    }

    #[test]
    fn same_frame_has_no_change() {
        assert!(changed(&blank(), &blank()).is_empty());
        // a faint change is noise
        let mut faint = blank();
        faint.put_pixel(5, 5, Rgb([250, 250, 250]));
        assert!(changed(&blank(), &faint).is_empty());
    }

    #[test]
    fn touching_tiles_make_one_rect() {
        let mut new = blank();
        for x in 30..70 {
            new.put_pixel(x, 40, Rgb([0, 0, 0]));
        }
        new.put_pixel(300, 150, Rgb([0, 0, 0]));
        let mut got = changed(&blank(), &new);
        got.sort_by_key(|r| r.x);
        assert_eq!(
            got,
            [
                Rect {
                    x: 0,
                    y: 32,
                    width: 96,
                    height: 32
                },
                Rect {
                    x: 288,
                    y: 128,
                    width: 32,
                    height: 32
                },
            ]
        );
    }

    #[test]
    fn no_change_reuses_the_map_without_a_run() {
        let prior = Cached {
            frame: blank(),
            elements: vec![el(10, 10, "kept")],
        };
        let mut runs = 0;
        let got = update(Some(prior), &blank(), &mut |_, _| {
            runs += 1;
            Ok(vec![])
        })
        .unwrap();
        assert_eq!(runs, 0);
        let Outcome::Same(same) = got else {
            panic!("expected the same map")
        };
        assert_eq!(same.elements[0].name, "kept");
    }

    #[test]
    fn one_change_re_maps_only_its_region() {
        let prior = Cached {
            frame: blank(),
            elements: vec![el(10, 10, "kept"), el(200, 100, "stale")],
        };
        let mut new = blank();
        new.put_pixel(210, 105, Rgb([0, 0, 0]));
        let mut seen = Vec::new();
        let got = new_elements(
            update(Some(prior), &new, &mut |img, _| {
                seen.push(img.dimensions());
                Ok(vec![el(1, 1, "fresh")])
            })
            .unwrap(),
        );
        // one tile (192..224, 96..128) plus the pad
        assert_eq!(seen, [(64, 64)]);
        let names: Vec<_> = got.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["kept", "fresh"]);
        // the fresh element moved from patch to frame pixels
        assert_eq!((got[1].rect.x, got[1].rect.y), (177, 81));
    }

    #[test]
    fn a_big_change_runs_a_full_map() {
        let prior = Cached {
            frame: blank(),
            elements: vec![el(10, 10, "old")],
        };
        let new = RgbImage::from_pixel(320, 160, Rgb([0, 0, 0]));
        let mut sizes = Vec::new();
        let got = new_elements(
            update(Some(prior), &new, &mut |img, cap| {
                sizes.push((img.dimensions(), cap));
                Ok(vec![el(5, 5, "new")])
            })
            .unwrap(),
        );
        assert_eq!(sizes, [((320, 160), f32::INFINITY)]);
        assert_eq!(got[0].name, "new");
    }

    #[test]
    fn the_theme_is_part_of_the_key() {
        let a = Key {
            image_path: "app.exe".into(),
            class: "App".into(),
            width: 10,
            height: 10,
            dpi: 96,
            dark: false,
        };
        let b = Key {
            dark: true,
            ..a.clone()
        };
        put(
            a.clone(),
            Cached {
                frame: RgbImage::new(10, 10),
                elements: vec![],
            },
        );
        assert!(get(&a).is_some());
        assert!(get(&b).is_none());
    }
}
