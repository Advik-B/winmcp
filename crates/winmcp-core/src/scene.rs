use std::path::PathBuf;

use jiff::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Rect;

/// The desktop itself, as the `desktop` tool returns it. See "A world model,
/// not a screen scraper" in the whitepaper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    /// Primary first, then left to right and top to bottom.
    pub monitors: Vec<Monitor>,
    pub wallpaper: WallpaperStyle,
    pub icons: IconLayout,
    pub theme: Theme,
    /// The changes that can be undone, oldest first.
    pub changes: Vec<ChangeInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Monitor {
    /// The number Claude passes as `monitor`. It holds until a monitor is
    /// added or removed.
    pub index: u32,
    /// The path that IDesktopWallpaper keys this monitor by. Empty when the
    /// wallpaper service does not know it.
    pub device_path: String,
    /// The GDI name, such as `\\.\DISPLAY1`.
    pub name: String,
    pub primary: bool,
    pub rect: Rect,
    /// The monitor without the taskbar. Desktop grid cells count from its
    /// top-left.
    pub work_area: Rect,
    pub dpi: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<PathBuf>,
}

/// How the wallpaper fills each monitor. Windows keeps one position for all
/// monitors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperPosition {
    Center,
    Tile,
    Stretch,
    Fit,
    Fill,
    /// One image across all monitors.
    Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallpaperStyle {
    pub position: WallpaperPosition,
    /// The colour around an image that does not fill the monitor, as
    /// `#rrggbb`.
    pub background: String,
    /// True while a slideshow changes the wallpaper on its own.
    pub slideshow: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

/// A desktop grid cell. Columns and rows count from 0 at the top-left of the
/// monitor's work area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GridCell {
    pub monitor: u32,
    pub column: i32,
    pub row: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconLayout {
    /// While on, Explorer places the icons itself and a move does not stick.
    pub auto_arrange: bool,
    /// While on, Explorer moves each icon to the nearest grid cell.
    pub snap_to_grid: bool,
    /// The size of one grid cell, in pixels.
    pub cell: Size,
    /// Where Explorer's grid starts inside each work area: column 0, row 0
    /// is at `work_area.x + margin.width`, `work_area.y + margin.height`.
    pub margin: Size,
    pub icons: Vec<Icon>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Icon {
    /// `i1`, `i2` and so on. An id holds until the next `desktop` call.
    pub id: String,
    pub name: String,
    /// The icon's grid cell rect, in screen pixels.
    pub rect: Rect,
    /// The cell that holds the icon's centre. None when the centre is on no
    /// monitor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<GridCell>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
}

/// The Windows colours: light or dark mode and the accent colour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theme {
    /// The mode of apps.
    pub apps: ThemeMode,
    /// The mode of Windows itself: the taskbar, Start and the notification
    /// area.
    pub system: ThemeMode,
    /// The accent colour, as `#rrggbb`.
    pub accent: String,
    /// True when Windows picks the accent from the wallpaper itself.
    pub automatic_accent: bool,
    /// The accent shows on Start and the taskbar. Windows shows it only while
    /// `system` is dark.
    pub accent_on_taskbar: bool,
    /// The accent shows on window title bars and borders.
    pub accent_on_title_bars: bool,
}

/// A kind of system setting. Each kind has its own consent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingKind {
    /// Where the desktop icons sit, and the auto-arrange and snap-to-grid
    /// flags.
    DesktopIcons,
    /// The wallpaper of each monitor, its position and the background colour.
    Wallpaper,
    /// Light or dark mode, the accent colour, and where the accent shows.
    Theme,
}

impl SettingKind {
    /// The setting's name for the person.
    pub fn label(self) -> &'static str {
        match self {
            SettingKind::DesktopIcons => "Desktop icons",
            SettingKind::Wallpaper => "Wallpaper",
            SettingKind::Theme => "Theme and accent colour",
        }
    }

    /// Every kind, in the order a prompt for several kinds asks.
    pub const ALL: [SettingKind; 3] = [
        SettingKind::DesktopIcons,
        SettingKind::Wallpaper,
        SettingKind::Theme,
    ];
}

/// One change in the undo history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeInfo {
    /// `u1`, `u2` and so on. Pass it as `change` to undo back to it.
    pub id: String,
    pub setting: SettingKind,
    /// What the change did, in words.
    pub what: String,
    pub at: Timestamp,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wire_names() {
        assert_eq!(json!(WallpaperPosition::Fill), json!("fill"));
        assert_eq!(json!(WallpaperPosition::Span), json!("span"));
        assert_eq!(json!(SettingKind::DesktopIcons), json!("desktop_icons"));
        assert_eq!(json!(SettingKind::Wallpaper), json!("wallpaper"));
        assert_eq!(json!(SettingKind::Theme), json!("theme"));
        assert_eq!(json!(ThemeMode::Dark), json!("dark"));
    }

    #[test]
    fn scene_round_trip() {
        let rect = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let scene = Scene {
            monitors: vec![Monitor {
                index: 0,
                device_path: r"\\?\DISPLAY#X".into(),
                name: r"\\.\DISPLAY1".into(),
                primary: true,
                rect,
                work_area: Rect {
                    height: 1032,
                    ..rect
                },
                dpi: 96,
                wallpaper: Some(r"C:\Windows\Web\Wallpaper\Windows\img0.jpg".into()),
            }],
            wallpaper: WallpaperStyle {
                position: WallpaperPosition::Fill,
                background: "#000000".into(),
                slideshow: false,
            },
            icons: IconLayout {
                auto_arrange: false,
                snap_to_grid: true,
                cell: Size {
                    width: 75,
                    height: 100,
                },
                margin: Size {
                    width: 15,
                    height: 2,
                },
                icons: vec![
                    Icon {
                        id: "i1".into(),
                        name: "Recycle Bin".into(),
                        rect: Rect {
                            x: 0,
                            y: 0,
                            width: 75,
                            height: 100,
                        },
                        cell: Some(GridCell {
                            monitor: 0,
                            column: 0,
                            row: 0,
                        }),
                    },
                    Icon {
                        id: "i2".into(),
                        name: "Lost".into(),
                        rect: Rect {
                            x: -500,
                            y: -500,
                            width: 75,
                            height: 100,
                        },
                        cell: None,
                    },
                ],
            },
            theme: Theme {
                apps: ThemeMode::Dark,
                system: ThemeMode::Dark,
                accent: "#0078d4".into(),
                automatic_accent: false,
                accent_on_taskbar: false,
                accent_on_title_bars: false,
            },
            changes: vec![ChangeInfo {
                id: "u1".into(),
                setting: SettingKind::Wallpaper,
                what: "set the wallpaper of monitor 0".into(),
                at: "2026-12-30T12:00:00Z".parse().unwrap(),
            }],
        };
        let v = json!(scene);
        assert!(v["icons"]["icons"][1].get("cell").is_none());
        let back: Scene = serde_json::from_value(v).unwrap();
        assert_eq!(back, scene);
    }
}
