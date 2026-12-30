//! The elements of the last element map of each window, so `act` can find
//! `e7` again without walking the tree.

use std::sync::{LazyLock, Mutex};

use uiautomation::UIElement;

/// Claude rarely juggles more windows than this at once.
const WINDOWS: usize = 16;

/// SAFETY: every thread that touches a cached element has joined the COM MTA
/// first (`element_map` through `UIAutomation::new`, `act` through
/// `CoInitializeEx`), and MTA objects may be called from any MTA thread. The
/// crate marks them !Send only because it cannot know the apartment.
struct SendElement(UIElement);

unsafe impl Send for SendElement {}

/// One window's id and its elements.
type Map = (String, Vec<SendElement>);

/// Most recent last.
static MAPS: LazyLock<Mutex<Vec<Map>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Replaces the map of `window`. Element `eN` is `elements[N - 1]`.
pub(super) fn store(window: &str, elements: Vec<UIElement>) {
    let mut maps = MAPS.lock().unwrap();
    maps.retain(|(id, _)| id != window);
    if maps.len() == WINDOWS {
        maps.remove(0);
    }
    let elements = elements.into_iter().map(SendElement).collect();
    maps.push((window.to_owned(), elements));
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Lookup {
    NoMap,
    NoElement,
}

pub(super) fn get(window: &str, element: &str) -> Result<UIElement, Lookup> {
    let maps = MAPS.lock().unwrap();
    let (_, elements) = maps
        .iter()
        .find(|(id, _)| id == window)
        .ok_or(Lookup::NoMap)?;
    let n: usize = element
        .strip_prefix('e')
        .and_then(|n| n.parse().ok())
        .ok_or(Lookup::NoElement)?;
    n.checked_sub(1)
        .and_then(|i| elements.get(i))
        .map(|e| e.0.clone())
        .ok_or(Lookup::NoElement)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_window_and_element() {
        store("0xabc", Vec::new());
        assert_eq!(get("0xdef", "e1").unwrap_err(), Lookup::NoMap);
        assert_eq!(get("0xabc", "e1").unwrap_err(), Lookup::NoElement);
        assert_eq!(get("0xabc", "e0").unwrap_err(), Lookup::NoElement);
        assert_eq!(get("0xabc", "button").unwrap_err(), Lookup::NoElement);
    }

    #[test]
    fn keeps_the_last_windows() {
        for i in 0..WINDOWS + 2 {
            store(&format!("0x{i}"), Vec::new());
        }
        assert_eq!(get("0x0", "e1").unwrap_err(), Lookup::NoMap);
        assert_eq!(get("0x2", "e1").unwrap_err(), Lookup::NoElement);
    }
}
