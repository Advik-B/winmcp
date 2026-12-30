//! The icon layout as the scene shows it, and the ids of the last read, so
//! `arrange` can find `i3` again.
//!
//! An id maps to the item's parsing name, not to its place in the view. A
//! move looks the name up again, so a renamed or deleted icon gives an error
//! and never moves another one.

use std::sync::Mutex;

use winmcp_core::{Icon, IconLayout, Monitor};

use super::SceneError;
use super::monitors::Grid;
use crate::com::desktop::Layout;

/// The parsing names from the last read. Icon `iN` is `KEYS[N - 1]`.
static KEYS: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// The grid the icons of `layout` sit on.
pub fn grid(layout: &Layout, monitors: &[Monitor]) -> Grid {
    let rects: Vec<_> = layout.items.iter().map(|i| i.rect).collect();
    Grid::measure(monitors, layout.cell, &rects)
}

/// The scene's view of `layout`. It replaces the ids of the last read.
pub fn icon_layout(layout: Layout, monitors: &[Monitor]) -> IconLayout {
    let grid = grid(&layout, monitors);
    let mut keys = Vec::with_capacity(layout.items.len());
    let icons = layout
        .items
        .into_iter()
        .enumerate()
        .map(|(i, item)| {
            keys.push(item.key);
            Icon {
                id: format!("i{}", i + 1),
                name: item.name,
                rect: item.rect,
                cell: grid.cell_of(monitors, item.rect),
            }
        })
        .collect();
    *KEYS.lock().unwrap() = Some(keys);
    IconLayout {
        auto_arrange: layout.auto_arrange,
        snap_to_grid: layout.snap_to_grid,
        cell: layout.cell,
        margin: grid.margin,
        icons,
    }
}

/// The parsing name behind an icon id from the last read.
pub fn key(id: &str) -> Result<String, SceneError> {
    let keys = KEYS.lock().unwrap();
    let keys = keys.as_ref().ok_or(SceneError::NoScene)?;
    id.strip_prefix('i')
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| keys.get(i))
        .cloned()
        .ok_or_else(|| SceneError::NoIcon(id.to_owned()))
}

#[cfg(test)]
mod tests {
    use winmcp_core::{Rect, Size};

    use super::*;
    use crate::com::desktop::Item;

    #[test]
    fn ids_map_to_keys() {
        let layout = Layout {
            auto_arrange: false,
            snap_to_grid: false,
            cell: Size {
                width: 75,
                height: 100,
            },
            items: vec![Item {
                key: r"C:\Users\x\Desktop\a.txt".into(),
                name: "a.txt".into(),
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 75,
                    height: 100,
                },
            }],
        };
        let scene = icon_layout(layout, &[]);
        assert_eq!(scene.icons[0].id, "i1");
        assert_eq!(scene.icons[0].cell, None);
        assert_eq!(key("i1").unwrap(), r"C:\Users\x\Desktop\a.txt");
        for bad in ["i0", "i2", "e1", "i", "1"] {
            assert!(matches!(key(bad), Err(SceneError::NoIcon(_))), "{bad}");
        }
    }
}
