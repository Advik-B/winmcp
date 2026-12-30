//! The monitors, and the desktop grid formula.
//!
//! The formula, which the tool descriptions repeat for Claude:
//!
//! - cell to pixels: `x = work_area.x + margin.width + column * cell.width`,
//!   `y = work_area.y + margin.height + row * cell.height` (the cell's
//!   top-left)
//! - pixels to cell: `column = floor((x - work_area.x - margin.width) /
//!   cell.width)`, and the same for rows, from the icon's centre, on the
//!   monitor that holds it
//!
//! Columns and rows count from 0, and stay inside the work area. The margin
//! is where Explorer's own grid starts, measured from the icons.

use std::mem::size_of;

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
    MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::core::{BOOL, PCWSTR};
use winmcp_core::{GridCell, Monitor, Rect, Size};

/// MONITORINFOF_PRIMARY
const PRIMARY: u32 = 1;

/// EDD_GET_DEVICE_INTERFACE_NAME: DeviceID becomes the monitor's interface
/// path, the same path IDesktopWallpaper keys monitors by.
const INTERFACE_NAME: u32 = 1;

/// The monitors, primary first, then left to right and top to bottom.
/// `wallpaper` is left empty for the wallpaper service.
pub fn list() -> Vec<Monitor> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut handles as *mut _ as isize),
        )
    };
    let mut out: Vec<Monitor> = handles.into_iter().filter_map(read).collect();
    out.sort_by_key(|m| (!m.primary, m.rect.x, m.rect.y));
    for (i, m) in out.iter_mut().enumerate() {
        m.index = i as u32;
    }
    out
}

unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the &mut Vec that list passed in, alive for the whole enum
    let handles = unsafe { &mut *(lparam.0 as *mut Vec<HMONITOR>) };
    handles.push(h);
    true.into()
}

fn read(h: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let ok = unsafe { GetMonitorInfoW(h, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) };
    if !ok.as_bool() {
        return None;
    }
    let (mut dpi, mut _y) = (96, 96);
    let _ = unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dpi, &mut _y) };
    let n = info.szDevice.iter().position(|c| *c == 0).unwrap_or(32);
    Some(Monitor {
        index: 0,
        device_path: interface_path(&info.szDevice).unwrap_or_default(),
        name: String::from_utf16_lossy(&info.szDevice[..n]),
        primary: info.monitorInfo.dwFlags & PRIMARY != 0,
        rect: rect(info.monitorInfo.rcMonitor),
        work_area: rect(info.monitorInfo.rcWork),
        dpi,
        wallpaper: None,
    })
}

/// The interface path of the first monitor on the GDI device `name`, such
/// as `\\?\DISPLAY#CMN1652#...`.
fn interface_path(name: &[u16; 32]) -> Option<String> {
    let mut dd = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    let ok = unsafe { EnumDisplayDevicesW(PCWSTR(name.as_ptr()), 0, &mut dd, INTERFACE_NAME) };
    if !ok.as_bool() {
        return None;
    }
    let n = dd
        .DeviceID
        .iter()
        .position(|c| *c == 0)
        .unwrap_or(dd.DeviceID.len());
    let path = String::from_utf16_lossy(&dd.DeviceID[..n]);
    (!path.is_empty()).then_some(path)
}

pub(crate) fn rect(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    }
}

fn holds(r: &Rect, x: i32, y: i32) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height
}

/// The monitor that holds the screen point.
pub fn monitor_at(monitors: &[Monitor], x: i32, y: i32) -> Option<&Monitor> {
    monitors.iter().find(|m| holds(&m.rect, x, y))
}

/// The desktop grid: the cell size, and where column 0, row 0 starts inside
/// each work area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub cell: Size,
    pub margin: Size,
}

impl Grid {
    /// How many whole cells fit across and down the work area.
    pub fn size(&self, m: &Monitor) -> (i32, i32) {
        (
            (m.work_area.width - self.margin.width) / self.cell.width.max(1),
            (m.work_area.height - self.margin.height) / self.cell.height.max(1),
        )
    }

    /// The screen point of a cell's top-left, or None when the cell is
    /// outside the monitor's work area.
    pub fn to_screen(&self, m: &Monitor, column: i32, row: i32) -> Option<(i32, i32)> {
        let (columns, rows) = self.size(m);
        if column < 0 || row < 0 || column >= columns || row >= rows {
            return None;
        }
        Some((
            m.work_area.x + self.margin.width + column * self.cell.width,
            m.work_area.y + self.margin.height + row * self.cell.height,
        ))
    }

    /// The cell that holds the centre of `rect`, or None when the centre is
    /// on no monitor's work area.
    pub fn cell_of(&self, monitors: &[Monitor], rect: Rect) -> Option<GridCell> {
        let (x, y) = (rect.x + rect.width / 2, rect.y + rect.height / 2);
        let m = monitors.iter().find(|m| holds(&m.work_area, x, y))?;
        Some(GridCell {
            monitor: m.index,
            column: (x - m.work_area.x - self.margin.width).div_euclid(self.cell.width.max(1)),
            row: (y - m.work_area.y - self.margin.height).div_euclid(self.cell.height.max(1)),
        })
    }

    /// The grid that `rects` sit on: the most common offset of their
    /// top-left from the cell grid of their monitor. Zero with no rects.
    pub fn measure(monitors: &[Monitor], cell: Size, rects: &[Rect]) -> Grid {
        let (w, h) = (cell.width.max(1), cell.height.max(1));
        let mut dx = Vec::new();
        let mut dy = Vec::new();
        for r in rects {
            if let Some(m) = monitors.iter().find(|m| holds(&m.work_area, r.x, r.y)) {
                dx.push((r.x - m.work_area.x).rem_euclid(w));
                dy.push((r.y - m.work_area.y).rem_euclid(h));
            }
        }
        Grid {
            cell,
            margin: Size {
                width: most_common(dx),
                height: most_common(dy),
            },
        }
    }
}

fn most_common(mut v: Vec<i32>) -> i32 {
    v.sort_unstable();
    let mut best = (0, 0);
    for run in v.chunk_by(|a, b| a == b) {
        if run.len() > best.1 {
            best = (run[0], run.len());
        }
    }
    best.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(index: u32, x: i32, width: i32, height: i32) -> Monitor {
        let rect = Rect {
            x,
            y: 0,
            width,
            height,
        };
        Monitor {
            index,
            device_path: String::new(),
            name: String::new(),
            primary: index == 0,
            rect,
            // a taskbar along the bottom
            work_area: Rect {
                height: height - 48,
                ..rect
            },
            dpi: 96,
            wallpaper: None,
        }
    }

    const GRID: Grid = Grid {
        cell: Size {
            width: 75,
            height: 100,
        },
        margin: Size {
            width: 0,
            height: 0,
        },
    };

    /// The worked example in the `arrange` description.
    #[test]
    fn the_worked_example() {
        let m = monitor(0, 0, 1920, 1080);
        assert_eq!(GRID.to_screen(&m, 2, 3), Some((150, 300)));
        let margin = Grid {
            margin: Size {
                width: 15,
                height: 2,
            },
            ..GRID
        };
        assert_eq!(margin.to_screen(&m, 2, 3), Some((165, 302)));
    }

    #[test]
    fn cells_outside_the_work_area_are_refused() {
        let m = monitor(0, 0, 1920, 1080);
        assert_eq!(GRID.size(&m), (25, 10));
        assert_eq!(GRID.to_screen(&m, 24, 9), Some((1800, 900)));
        assert_eq!(GRID.to_screen(&m, 25, 0), None);
        assert_eq!(GRID.to_screen(&m, 0, 10), None);
        assert_eq!(GRID.to_screen(&m, -1, 0), None);
    }

    #[test]
    fn round_trip_on_two_monitors() {
        let monitors = [monitor(0, 0, 1920, 1080), monitor(1, 1920, 2560, 1440)];
        for grid in [
            GRID,
            Grid {
                margin: Size {
                    width: 15,
                    height: 2,
                },
                ..GRID
            },
        ] {
            for m in &monitors {
                let (columns, rows) = grid.size(m);
                for column in [0, 1, columns - 1] {
                    for row in [0, 1, rows - 1] {
                        let (x, y) = grid.to_screen(m, column, row).unwrap();
                        let r = Rect {
                            x,
                            y,
                            width: grid.cell.width,
                            height: grid.cell.height,
                        };
                        assert_eq!(
                            grid.cell_of(&monitors, r),
                            Some(GridCell {
                                monitor: m.index,
                                column,
                                row
                            })
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn measures_the_margin() {
        let monitors = [monitor(0, 0, 2560, 1600)];
        let cell = Size {
            width: 133,
            height: 208,
        };
        let at = |x, y| Rect {
            x,
            y,
            width: 133,
            height: 208,
        };
        // from a real desktop: Explorer's grid starts at (15, 2)
        let rects = [
            at(15, 2),
            at(15, 210),
            at(2409, 626),
            at(2409, 1042),
            at(700, 700),
        ];
        let grid = Grid::measure(&monitors, cell, &rects);
        assert_eq!(
            grid.margin,
            Size {
                width: 15,
                height: 2
            }
        );
        assert_eq!(grid.cell_of(&monitors, at(2409, 626)).unwrap().column, 18);
        assert_eq!(Grid::measure(&monitors, cell, &[]).margin.width, 0);
    }

    #[test]
    fn off_screen_has_no_cell() {
        let monitors = [monitor(0, 0, 1920, 1080)];
        let r = Rect {
            x: -500,
            y: -500,
            width: 75,
            height: 100,
        };
        assert_eq!(GRID.cell_of(&monitors, r), None);
        assert!(monitor_at(&monitors, -1, 0).is_none());
        assert_eq!(monitor_at(&monitors, 0, 0).map(|m| m.index), Some(0));
    }

    #[test]
    fn real_monitors() {
        let _ = unsafe {
            windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
                windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
        };
        let monitors = list();
        assert!(!monitors.is_empty());
        assert_eq!(monitors.iter().filter(|m| m.primary).count(), 1);
        assert!(monitors[0].primary);
        for (i, m) in monitors.iter().enumerate() {
            assert_eq!(m.index, i as u32);
            assert!(m.name.starts_with(r"\\.\"), "{m:?}");
            assert!(m.work_area.width > 0 && m.work_area.height > 0, "{m:?}");
        }
    }
}
