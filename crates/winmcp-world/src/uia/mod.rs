//! The UIA element tree of each relevant window, cached and patched on
//! WinEvents, because a full walk is slow.
//!
//! For now each map is one fresh cross-process round trip, and the cache
//! only keeps the last map's elements so `act` can find them again.

mod act;
mod cache;

pub use act::{Action, act};

use uiautomation::types::{ControlType, Handle, TreeScope, UIProperty};
use uiautomation::{UIAutomation, UIElement};
use windows::Win32::Foundation::HWND;
use winmcp_core::{Element, Rect, Source};

/// A busy app can have tens of thousands of controls, and Claude cannot use
/// that many anyway.
pub const MAX_ELEMENTS: usize = 1000;

#[derive(Debug, thiserror::Error)]
pub enum UiaError {
    #[error("UI Automation failed: {0}")]
    Failed(String),
    #[error("there is no element map of {0} yet. Capture it with mode `elements` first")]
    NoMap(String),
    #[error("the last element map has no element {0}. Capture again with mode `elements`")]
    NoElement(String),
    #[error("element {0} is gone from the app. Capture again with mode `elements`")]
    Gone(String),
    #[error(
        "{0} is a {1} element, and acting on vision and COM elements is not built yet. \
         Act on an `e` element from a UIA map"
    )]
    NotUia(String, &'static str),
    #[error(
        "element {element} does not support {action}. The higher action tiers are not built yet"
    )]
    Unsupported {
        element: String,
        action: &'static str,
    },
}

impl From<uiautomation::Error> for UiaError {
    fn from(e: uiautomation::Error) -> Self {
        Self::Failed(e.to_string())
    }
}

/// The on-screen controls of `hwnd`, in document order, with the window itself
/// first. The bool is true when `limit` cut the list short.
///
/// Runs on the calling thread and joins it to the COM MTA. Keeps the elements
/// under `window`, the window's id, for [`act`].
pub fn element_map(
    hwnd: HWND,
    window: &str,
    limit: usize,
) -> Result<(Vec<Element>, bool), UiaError> {
    let uia = UIAutomation::new()?;
    let cache = uia.create_cache_request()?;
    for p in [
        UIProperty::ControlType,
        UIProperty::Name,
        UIProperty::BoundingRectangle,
        UIProperty::AutomationId,
        UIProperty::IsOffscreen,
        UIProperty::IsEnabled,
    ] {
        cache.add_property(p)?;
    }

    let root = uia.element_from_handle(Handle::from(hwnd.0 as isize))?;
    let control_view = uia.get_control_view_condition()?;
    let found = root.find_all_build_cache(TreeScope::Subtree, &control_view, &cache)?;

    let mut out = Vec::new();
    let mut kept = Vec::new();
    let mut truncated = false;
    for el in found {
        let Some(rect) = on_screen_rect(&el) else {
            continue;
        };
        if out.len() == limit {
            truncated = true;
            break;
        }
        // ids only hold within one capture. Stable ones need the WinEvent cache.
        out.push(Element {
            id: format!("e{}", out.len() + 1),
            role: el
                .get_cached_control_type()
                .map(role_name)
                .unwrap_or_else(|_| "unknown".into()),
            name: el.get_cached_name().unwrap_or_default(),
            rect,
            source: Source::Uia,
            confidence: None,
        });
        kept.push(el);
    }
    cache::store(window, kept);
    Ok((out, truncated))
}

/// None for offscreen and empty elements, which Claude cannot act on.
fn on_screen_rect(el: &UIElement) -> Option<Rect> {
    if el.is_cached_offscreen().unwrap_or(false) {
        return None;
    }
    let r = el.get_cached_bounding_rectangle().ok()?;
    let rect = Rect {
        x: r.get_left(),
        y: r.get_top(),
        width: r.get_width(),
        height: r.get_height(),
    };
    (rect.width > 0 && rect.height > 0).then_some(rect)
}

/// The UIA control type name in lower case, such as "button" or "menuitem".
pub fn role_name(ct: ControlType) -> String {
    format!("{ct:?}").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_names() {
        assert_eq!(role_name(ControlType::Button), "button");
        assert_eq!(role_name(ControlType::MenuItem), "menuitem");
        assert_eq!(role_name(ControlType::Edit), "edit");
    }

    #[test]
    fn dead_window_is_an_error() {
        assert!(element_map(HWND(std::ptr::dangling_mut()), "0x1", 10).is_err());
    }
}
