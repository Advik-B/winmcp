//! The element map: elements from the best senses an app supports. See
//! "Element map sources" in the whitepaper.
//!
//! UIA comes first. A COM adapter adds what UIA does not show. When the
//! result is thin, the vision fallback reads the pixels. Ids carry the
//! source: `e` for UIA, `c` for COM and `v` for vision.

use image::RgbaImage;
use windows::Win32::Foundation::HWND;
use winmcp_core::{Element, ElementMap, Source, WindowInfo};

use crate::com::{self, ComError};
use crate::frame::{self, FrameError};
use crate::uia::{self, UiaError};
use crate::vision::{self, VisionError};

/// Fewer named elements than this, besides the window itself, is a thin
/// tree, and the vision fallback runs.
pub const THIN: usize = 3;

#[derive(Debug, thiserror::Error)]
pub enum MapError {
    #[error(transparent)]
    Uia(#[from] UiaError),
    #[error(transparent)]
    Com(#[from] ComError),
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error(transparent)]
    Vision(#[from] VisionError),
    #[error("no COM adapter knows windows of class {0}. Leave out `source`, or use `uia`")]
    NoAdapter(String),
}

/// The map, and a note for Claude when a sense could not help.
pub struct MapResult {
    pub map: ElementMap,
    pub note: Option<String>,
}

/// The element map of `hwnd`. `pick` limits it to one sense. `frame` is a
/// frame of the window taken at the same moment, if the caller has one.
pub fn element_map(
    hwnd: HWND,
    window: WindowInfo,
    pick: Option<Source>,
    frame: Option<&RgbaImage>,
) -> Result<MapResult, MapError> {
    let mut notes = Vec::new();
    let mut truncated = false;
    let elements = match pick {
        Some(Source::Uia) => {
            let (els, cut) = uia::element_map(hwnd, &window.id, uia::MAX_ELEMENTS)?;
            truncated = cut;
            els
        }
        Some(Source::Com) => com::com_map(hwnd, &window)
            .ok_or_else(|| MapError::NoAdapter(window.class.clone()))??,
        Some(Source::Vision) => vision_of(hwnd, &window, frame)?,
        None => {
            let (mut els, cut) = uia::element_map(hwnd, &window.id, uia::MAX_ELEMENTS)?;
            truncated = cut;
            match com::com_map(hwnd, &window) {
                Some(Ok(extra)) => {
                    let fresh: Vec<_> = extra.into_iter().filter(|c| !shown(c, &els)).collect();
                    els.extend(fresh);
                }
                Some(Err(e)) => notes.push(format!("The COM adapter failed: {e}.")),
                None => {}
            }
            if is_thin(&els) {
                match vision_of(hwnd, &window, frame) {
                    Ok(seen) => els.extend(seen),
                    Err(e) => notes.push(format!(
                        "The UI Automation tree is thin, and the vision fallback could not \
                         run: {e}. Use mode `frame` to see the window."
                    )),
                }
            }
            els
        }
    };
    Ok(MapResult {
        map: ElementMap {
            window,
            elements,
            truncated,
        },
        note: (!notes.is_empty()).then(|| notes.join(" ")),
    })
}

fn vision_of(
    hwnd: HWND,
    window: &WindowInfo,
    frame: Option<&RgbaImage>,
) -> Result<Vec<Element>, MapError> {
    let grabbed;
    let img = match frame {
        Some(img) => img,
        None => {
            grabbed = frame::grab(hwnd)?;
            &grabbed
        }
    };
    Ok(vision::vision_map(window, img)?)
}

/// Fewer than [`THIN`] named elements besides the window and its chrome.
/// Every framed window has a title bar with named buttons (Minimize, Close)
/// and a System menu, so those say nothing about the app's own controls.
pub fn is_thin(elements: &[Element]) -> bool {
    let chrome: Vec<_> = elements
        .iter()
        .filter(|e| e.role == "titlebar" || (e.role == "menubar" && e.name.starts_with("System")))
        .map(|e| e.rect)
        .collect();
    // by centre, not by full containment: the caption buttons stick out of
    // the title bar by a pixel or two
    let in_chrome = |e: &Element| {
        let (x, y) = (e.rect.x + e.rect.width / 2, e.rect.y + e.rect.height / 2);
        chrome
            .iter()
            .any(|c| x >= c.x && y >= c.y && x < c.x + c.width && y < c.y + c.height)
    };
    elements
        .iter()
        .skip(1)
        .filter(|e| !e.name.trim().is_empty() && !in_chrome(e))
        .count()
        < THIN
}

/// Whether a UIA element already shows `el`: the same name, centred within
/// a few pixels.
fn shown(el: &Element, uia: &[Element]) -> bool {
    let centre = |e: &Element| (e.rect.x + e.rect.width / 2, e.rect.y + e.rect.height / 2);
    let (x, y) = centre(el);
    uia.iter().any(|u| {
        let (ux, uy) = centre(u);
        u.name == el.name && (ux - x).abs() <= 8 && (uy - y).abs() <= 8
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use winmcp_core::Rect;

    fn el(name: &str, x: i32, y: i32) -> Element {
        Element {
            id: String::new(),
            role: "button".into(),
            name: name.into(),
            rect: Rect {
                x,
                y,
                width: 40,
                height: 20,
            },
            source: Source::Uia,
            confidence: None,
        }
    }

    #[test]
    fn thin_counts_named_elements_past_the_window() {
        let window = el("Main window", 0, 0);
        assert!(is_thin(std::slice::from_ref(&window)));
        assert!(is_thin(&[
            window.clone(),
            el("a", 1, 1),
            el("", 2, 2),
            el("b", 3, 3)
        ]));
        assert!(!is_thin(&[
            window,
            el("a", 1, 1),
            el("b", 2, 2),
            el("c", 3, 3)
        ]));
    }

    #[test]
    fn the_title_bar_does_not_count() {
        let mut bar = el("My app", 0, 0);
        bar.role = "titlebar".into();
        bar.rect.width = 600;
        bar.rect.height = 30;
        let mut system = el("System", 0, 0);
        system.role = "menubar".into();
        let elements = [
            el("My app", 0, 0), // the window
            bar,
            el("Minimize", 450, 2),
            el("Maximize", 500, 2),
            el("Close", 550, 2),
            system,
        ];
        assert!(is_thin(&elements));
    }

    /// The UIA map of a real framed window with no controls, from a
    /// foreground run: the caption buttons stick out of the title bar.
    #[test]
    fn a_real_empty_window_is_thin() {
        let at = |role: &str, name: &str, x, y, width, height| Element {
            id: String::new(),
            role: role.into(),
            name: name.into(),
            rect: Rect {
                x,
                y,
                width,
                height,
            },
            source: Source::Uia,
            confidence: None,
        };
        let elements = [
            at("window", "WinMCP vision test", 200, 200, 641, 481),
            at("titlebar", "", 240, 203, 589, 50),
            at("menubar", "System", 212, 212, 40, 40),
            at("menuitem", "System", 212, 212, 40, 40),
            at("button", "Minimize", 584, 201, 83, 52),
            at("button", "Maximize", 666, 201, 82, 52),
            at("button", "Close", 747, 201, 83, 52),
        ];
        assert!(is_thin(&elements));
    }

    #[test]
    fn com_duplicates_of_uia_are_dropped() {
        let uia = [el("Recycle Bin", 100, 100)];
        assert!(shown(&el("Recycle Bin", 104, 98), &uia));
        assert!(!shown(&el("Recycle Bin", 300, 100), &uia));
        assert!(!shown(&el("Projects", 100, 100), &uia));
    }

    #[test]
    fn com_on_a_class_without_an_adapter_is_refused() {
        let window = WindowInfo {
            id: "0x1".into(),
            pid: 1,
            image_path: "x.exe".into(),
            class: "Notepad".into(),
            title: String::new(),
            rect: Rect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            z: 0,
            dpi: 96,
            minimized: false,
        };
        let err = element_map(HWND::default(), window, Some(Source::Com), None)
            .err()
            .expect("no error");
        assert!(matches!(err, MapError::NoAdapter(_)), "{err}");
    }
}
