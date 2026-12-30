//! The desktop icons: reading their layout and moving them, through the
//! desktop's IFolderView2. See "Desktop icons" in the whitepaper.
//!
//! Positions only stick with auto-arrange and snap-to-grid off, so a move
//! clears both flags first, and the undo state puts them back.

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    FWF_AUTOARRANGE, FWF_SNAPTOGRID, IFolderView2, IShellItem, SVGIO_ALLVIEW, SVSI_POSITIONITEM,
};
use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
use winmcp_core::{Rect, Size};

use super::ComError;
use super::shell::{self, Kind, View, display_name, parsing_name, shell};

/// The two folder flags that stop a position from sticking.
const MASK: u32 = (FWF_AUTOARRANGE.0 | FWF_SNAPTOGRID.0) as u32;

/// The desktop has no business holding more icons than this.
const MAX_ITEMS: i32 = 1000;

/// One desktop item.
#[derive(Debug, Clone)]
pub struct Item {
    /// The parsing name, which tells items apart.
    pub key: String,
    pub name: String,
    /// The grid cell rect, in screen pixels.
    pub rect: Rect,
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub auto_arrange: bool,
    pub snap_to_grid: bool,
    pub cell: Size,
    pub items: Vec<Item>,
}

/// Where one item was, in view-client points, which stay right when the
/// monitors move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placed {
    pub key: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
}

/// What a move replaced: enough to undo it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconsBefore {
    /// The FWF_AUTOARRANGE and FWF_SNAPTOGRID bits as they were.
    pub flags: u32,
    pub placed: Vec<Placed>,
}

/// Where a moved item landed, in screen pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    pub name: String,
    pub x: i32,
    pub y: i32,
}

fn desktop() -> Result<View, ComError> {
    shell::open_view(unsafe { GetShellWindow() }, Kind::Desktop)
}

fn flags(fv: &IFolderView2) -> Result<u32, ComError> {
    unsafe { fv.GetCurrentFolderFlags() }.map_err(shell("GetCurrentFolderFlags"))
}

fn spacing(fv: &IFolderView2) -> Result<Size, ComError> {
    let mut cell = POINT::default();
    unsafe { fv.GetSpacing(&mut cell) }.map_err(shell("GetSpacing"))?;
    Ok(Size {
        width: cell.x.max(1),
        height: cell.y.max(1),
    })
}

/// Every desktop item, with the folder flags and the grid cell size.
pub fn layout() -> Result<Layout, ComError> {
    let View { fv, origin, .. } = desktop()?;
    let cell = spacing(&fv)?;
    let flags = flags(&fv)?;
    let count = unsafe { fv.ItemCount(SVGIO_ALLVIEW) }.map_err(shell("ItemCount"))?;
    let mut items = Vec::new();
    for i in 0..count.min(MAX_ITEMS) {
        let Ok(pos) = shell::position(&fv, i) else {
            continue;
        };
        let Ok(item) = (unsafe { fv.GetItem::<IShellItem>(i) }) else {
            continue;
        };
        items.push(Item {
            key: parsing_name(&item).unwrap_or_default(),
            name: display_name(&item).unwrap_or_default(),
            rect: Rect {
                x: origin.x + pos.x,
                y: origin.y + pos.y,
                width: cell.width,
                height: cell.height,
            },
        });
    }
    Ok(Layout {
        auto_arrange: flags & FWF_AUTOARRANGE.0 as u32 != 0,
        snap_to_grid: flags & FWF_SNAPTOGRID.0 as u32 != 0,
        cell,
        items,
    })
}

/// Child PIDLs, freed on drop. A null slot is an item not found yet.
struct Pidls(Vec<*mut ITEMIDLIST>);

impl Drop for Pidls {
    fn drop(&mut self) {
        for p in self.0.iter().filter(|p| !p.is_null()) {
            unsafe { CoTaskMemFree(Some(*p as *const _)) };
        }
    }
}

/// The PIDL and display name of each key, in order. A key that is no longer
/// on the desktop is an error, so nothing moves by mistake.
fn find(fv: &IFolderView2, keys: &[&str]) -> Result<(Pidls, Vec<String>), ComError> {
    let count = unsafe { fv.ItemCount(SVGIO_ALLVIEW) }.map_err(shell("ItemCount"))?;
    let mut pidls = Pidls(vec![std::ptr::null_mut(); keys.len()]);
    let mut names = vec![String::new(); keys.len()];
    for i in 0..count.min(MAX_ITEMS) {
        let Ok(item) = (unsafe { fv.GetItem::<IShellItem>(i) }) else {
            continue;
        };
        let Ok(key) = parsing_name(&item) else {
            continue;
        };
        let Some(slot) = keys.iter().position(|k| *k == key) else {
            continue;
        };
        if !pidls.0[slot].is_null() {
            continue;
        }
        pidls.0[slot] = unsafe { fv.Item(i) }.map_err(shell("Item"))?;
        names[slot] = display_name(&item).unwrap_or_default();
    }
    if let Some(slot) = pidls.0.iter().position(|p| p.is_null()) {
        return Err(ComError::Gone(keys[slot].to_owned()));
    }
    Ok((pidls, names))
}

fn position_items(fv: &IFolderView2, pidls: &Pidls, points: &[POINT]) -> Result<(), ComError> {
    let apidl: Vec<*const ITEMIDLIST> = pidls.0.iter().map(|p| *p as *const _).collect();
    unsafe {
        fv.SelectAndPositionItems(
            apidl.len() as u32,
            apidl.as_ptr(),
            Some(points.as_ptr()),
            SVSI_POSITIONITEM.0 as u32,
        )
    }
    .map_err(shell("SelectAndPositionItems"))
}

/// Moves each item, named by its key, so its cell's top-left is at the
/// screen point. Turns off auto-arrange and snap-to-grid first. Returns the
/// state it replaced and where each item landed.
pub fn move_items(moves: &[(String, POINT)]) -> Result<(IconsBefore, Vec<Landed>), ComError> {
    let View { fv, origin, .. } = desktop()?;
    let keys: Vec<&str> = moves.iter().map(|(k, _)| k.as_str()).collect();
    let (pidls, names) = find(&fv, &keys)?;

    let old_flags = flags(&fv)? & MASK;
    let mut placed = Vec::with_capacity(moves.len());
    for ((pidl, name), key) in pidls.0.iter().zip(&names).zip(&keys) {
        let at = unsafe { fv.GetItemPosition(*pidl) }.map_err(shell("GetItemPosition"))?;
        placed.push(Placed {
            key: (*key).to_owned(),
            name: name.clone(),
            x: at.x,
            y: at.y,
        });
    }
    let before = IconsBefore {
        flags: old_flags,
        placed,
    };

    if old_flags != 0 {
        unsafe { fv.SetCurrentFolderFlags(MASK, 0) }.map_err(shell("SetCurrentFolderFlags"))?;
    }
    let points: Vec<POINT> = moves
        .iter()
        .map(|(_, p)| POINT {
            x: p.x - origin.x,
            y: p.y - origin.y,
        })
        .collect();
    position_items(&fv, &pidls, &points)?;

    let mut landed = Vec::with_capacity(moves.len());
    for (pidl, name) in pidls.0.iter().zip(names) {
        let at = unsafe { fv.GetItemPosition(*pidl) }.map_err(shell("GetItemPosition"))?;
        landed.push(Landed {
            name,
            x: origin.x + at.x,
            y: origin.y + at.y,
        });
    }
    Ok((before, landed))
}

/// Puts the items back where they were, then the folder flags. Returns a
/// note for each item that is gone.
pub fn restore(before: &IconsBefore) -> Result<Vec<String>, ComError> {
    let View { fv, .. } = desktop()?;
    let mut notes = Vec::new();
    let mut here = Vec::new();
    for p in &before.placed {
        match find(&fv, &[p.key.as_str()]) {
            Ok(_) => here.push(p),
            Err(ComError::Gone(_)) => {
                notes.push(format!("{} is no longer on the desktop.", p.name));
            }
            Err(e) => return Err(e),
        }
    }
    if !here.is_empty() {
        let keys: Vec<&str> = here.iter().map(|p| p.key.as_str()).collect();
        let (pidls, _) = find(&fv, &keys)?;
        let points: Vec<POINT> = here.iter().map(|p| POINT { x: p.x, y: p.y }).collect();
        position_items(&fv, &pidls, &points)?;
    }
    if flags(&fv)? & MASK != before.flags & MASK {
        unsafe { fv.SetCurrentFolderFlags(MASK, before.flags & MASK) }
            .map_err(shell("SetCurrentFolderFlags"))?;
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the real desktop, and changes nothing.
    #[test]
    fn reads_the_layout() {
        let _ = unsafe {
            windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
                windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
        };
        super::super::join_mta();
        let layout = layout().unwrap_or_else(|e| panic!("{e}"));
        assert!(layout.cell.width > 0 && layout.cell.height > 0);
        for item in &layout.items {
            assert!(!item.key.is_empty(), "{item:?}");
        }
        eprintln!("{} desktop items, {:?}", layout.items.len(), layout.cell);
    }

    #[test]
    fn a_missing_key_is_gone() {
        super::super::join_mta();
        let View { fv, .. } = desktop().unwrap_or_else(|e| panic!("{e}"));
        let err = find(&fv, &["C:\\no\\such\\item.winmcp"])
            .err()
            .expect("found it");
        assert!(matches!(err, ComError::Gone(_)), "{err}");
    }
}
