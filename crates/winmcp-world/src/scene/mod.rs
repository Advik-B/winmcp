//! The desktop itself: monitors, wallpaper state and the icon layout. See
//! "The desktop-organizing demo" in the whitepaper.
//!
//! A change comes in two steps. `plan_*` checks everything and resolves the
//! ids before the person is asked, so a bad call never opens a prompt. Then
//! `apply_*` makes the change and returns the state it replaced, for undo.

pub mod colour;
pub mod icons;
pub mod keep;
pub mod monitors;
pub mod theme;
pub mod wallpaper;

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::POINT;
use winmcp_core::{GridCell, IconLayout, Monitor, Scene, Size, ThemeMode, WallpaperPosition};

use crate::com::desktop::{self, IconsBefore, Landed, Layout};
use crate::com::{self, ComError};
use crate::history::History;
use colour::Rgb;
use monitors::Grid;
use theme::{Accent, ThemeBefore, ThemePlan};
use wallpaper::{WallpaperBefore, WallpaperPlan};

#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    #[error(transparent)]
    Com(#[from] ComError),
    #[error("the wallpaper service did not answer: {0}")]
    Wallpaper(String),
    #[error("there are no icon ids yet. Call `desktop` first")]
    NoScene,
    #[error("no icon has the id {0}. Call `desktop` again")]
    NoIcon(String),
    #[error("there is no monitor {0}. Call `desktop` to see the monitors")]
    NoMonitor(u32),
    #[error("{0} cannot be a wallpaper: {1}")]
    BadImage(String, String),
    #[error(
        "column {column}, row {row} is outside monitor {monitor}, which has columns 0 to \
         {last_column} and rows 0 to {last_row}"
    )]
    OffGrid {
        monitor: u32,
        column: i32,
        row: i32,
        last_column: i32,
        last_row: i32,
    },
    #[error("({0}, {1}) is on no monitor")]
    OffScreen(i32, i32),
    #[error("`{0}` is not a colour. Use #rrggbb, such as #1e3a5f")]
    BadColour(String),
    #[error("{0} appears twice in one call")]
    Twice(String),
    #[error("the theme could not be written: {0}")]
    Theme(String),
    #[error(transparent)]
    Colour(#[from] colour::ReadError),
    #[error("the primary monitor has no wallpaper to take colours from")]
    NoWallpaper,
}

/// The scene, and a note for Claude when a part could not be read.
pub struct SceneRead {
    pub scene: Scene,
    pub notes: Vec<String>,
}

/// Reads the whole scene. It replaces the icon ids of the last read.
pub fn read() -> Result<SceneRead, SceneError> {
    com::join_mta();
    let mut notes = Vec::new();
    let mut monitors = monitors::list();
    let wallpaper = wallpaper::read(&mut monitors)?;
    let layout = desktop::layout().unwrap_or_else(|e| {
        notes.push(format!(
            "The desktop icons could not be read: {e}. They may be hidden."
        ));
        Layout {
            auto_arrange: false,
            snap_to_grid: false,
            cell: Size {
                width: 0,
                height: 0,
            },
            items: Vec::new(),
        }
    });
    let icons: IconLayout = icons::icon_layout(layout, &monitors);
    Ok(SceneRead {
        scene: Scene {
            monitors,
            wallpaper,
            icons,
            theme: theme::read(),
            changes: History::default().list(),
        },
        notes,
    })
}

/// Where Claude wants an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The cell's top-left, in screen pixels.
    At {
        x: i32,
        y: i32,
    },
    Cell(GridCell),
}

/// A checked icon move, ready to apply.
#[derive(Debug, Clone)]
pub struct MovePlan {
    /// Each icon's parsing name and the screen point for its top-left.
    pub moves: Vec<(String, POINT)>,
    /// The icons' names, in the same order, for the prompt and the audit.
    pub names: Vec<String>,
    /// True when auto-arrange or snap-to-grid is on and the move turns it off.
    pub clears_flags: bool,
}

/// Checks a move of icons, named by their ids from the last read.
pub fn plan_moves(moves: &[(String, Place)]) -> Result<MovePlan, SceneError> {
    com::join_mta();
    let monitors = monitors::list();
    let layout = desktop::layout()?;
    let grid = icons::grid(&layout, &monitors);
    let mut plan = MovePlan {
        moves: Vec::new(),
        names: Vec::new(),
        clears_flags: layout.auto_arrange || layout.snap_to_grid,
    };
    for (id, place) in moves {
        let key = icons::key(id)?;
        if plan.moves.iter().any(|(k, _)| *k == key) {
            return Err(SceneError::Twice(id.clone()));
        }
        let item = layout
            .items
            .iter()
            .find(|i| i.key == key)
            .ok_or_else(|| ComError::Gone(id.clone()))?;
        let (x, y) = to_screen(*place, &monitors, grid)?;
        plan.names.push(item.name.clone());
        plan.moves.push((key, POINT { x, y }));
    }
    Ok(plan)
}

fn to_screen(place: Place, monitors: &[Monitor], grid: Grid) -> Result<(i32, i32), SceneError> {
    match place {
        Place::At { x, y } => {
            monitors::monitor_at(monitors, x, y).ok_or(SceneError::OffScreen(x, y))?;
            Ok((x, y))
        }
        Place::Cell(c) => {
            let m = monitors
                .iter()
                .find(|m| m.index == c.monitor)
                .ok_or(SceneError::NoMonitor(c.monitor))?;
            grid.to_screen(m, c.column, c.row).ok_or_else(|| {
                let (columns, rows) = grid.size(m);
                SceneError::OffGrid {
                    monitor: c.monitor,
                    column: c.column,
                    row: c.row,
                    last_column: columns - 1,
                    last_row: rows - 1,
                }
            })
        }
    }
}

/// Moves the icons. Returns the state it replaced and where each landed.
pub fn apply_moves(plan: &MovePlan) -> Result<(IconsBefore, Vec<Landed>), SceneError> {
    com::join_mta();
    Ok(desktop::move_items(&plan.moves)?)
}

/// Checks a wallpaper change: each monitor index with its image, and the
/// shared position and background colour.
pub fn plan_wallpapers(
    set: &[(u32, PathBuf)],
    position: Option<WallpaperPosition>,
    background: Option<&str>,
) -> Result<WallpaperPlan, SceneError> {
    com::join_mta();
    let mut monitors = monitors::list();
    wallpaper::read(&mut monitors)?;
    let mut plan = WallpaperPlan {
        set: Vec::new(),
        position,
        background: background
            .map(|s| wallpaper::parse_colour(s).ok_or_else(|| SceneError::BadColour(s.into())))
            .transpose()?,
    };
    for (index, image) in set {
        let m = monitors
            .iter()
            .find(|m| m.index == *index && !m.device_path.is_empty())
            .ok_or(SceneError::NoMonitor(*index))?;
        if plan.set.iter().any(|(i, _, _)| i == index) {
            return Err(SceneError::Twice(format!("monitor {index}")));
        }
        let image = wallpaper::validate_image(image)?;
        plan.set.push((*index, m.device_path.clone(), image));
    }
    Ok(plan)
}

/// Changes the wallpapers. Returns the state it replaced, with copies of the
/// old pictures in `keep_dir`, and a note for each one it could not keep.
pub fn apply_wallpapers(
    plan: &WallpaperPlan,
    keep_dir: Option<&Path>,
) -> Result<(WallpaperBefore, Vec<String>), SceneError> {
    com::join_mta();
    wallpaper::apply(plan, keep_dir)
}

/// A mode Claude asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeChoice {
    Fixed(ThemeMode),
    /// Light for a bright wallpaper, dark otherwise.
    Wallpaper,
}

/// An accent Claude asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccentChoice {
    Colour(Rgb),
    /// WinMCP takes the wallpaper's main colour.
    Wallpaper,
    /// Windows picks it from the wallpaper, now and on every change.
    Automatic,
}

/// A theme change as Claude asks for it. None leaves a part as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ThemeAsk {
    pub apps: Option<ModeChoice>,
    pub system: Option<ModeChoice>,
    pub accent: Option<AccentChoice>,
    pub accent_on_taskbar: Option<bool>,
    pub accent_on_title_bars: Option<bool>,
}

/// A checked theme change, and the wallpaper it read, if any.
#[derive(Debug, Clone)]
pub struct ThemeChange {
    pub plan: ThemePlan,
    pub wallpaper: Option<PathBuf>,
}

/// The picture on the primary monitor: its file, or Windows' own copy of it
/// when the file is gone.
fn primary_picture() -> Result<PathBuf, SceneError> {
    let mut monitors = monitors::list();
    wallpaper::read(&mut monitors)?;
    let path = monitors
        .iter()
        .find(|m| m.primary)
        .and_then(|m| m.wallpaper.clone())
        .ok_or(SceneError::NoWallpaper)?;
    if path.is_file() {
        return Ok(path);
    }
    std::env::var_os("APPDATA")
        .map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Themes\TranscodedWallpaper"))
        .filter(|p| p.is_file())
        .ok_or(SceneError::NoWallpaper)
}

/// Resolves the choices that read the wallpaper, so the prompt shows the
/// exact colours.
pub fn plan_theme(ask: ThemeAsk) -> Result<ThemeChange, SceneError> {
    com::join_mta();
    let wants = |m: Option<ModeChoice>| m == Some(ModeChoice::Wallpaper);
    let mut wallpaper = None;
    let mut reading = None;
    if wants(ask.apps) || wants(ask.system) || ask.accent == Some(AccentChoice::Wallpaper) {
        let path = primary_picture()?;
        reading = Some(colour::read_wallpaper(&path)?);
        wallpaper = Some(path);
    }
    let mode = |m: Option<ModeChoice>| {
        m.map(|m| match (m, reading) {
            (ModeChoice::Fixed(f), _) => f,
            (ModeChoice::Wallpaper, Some(r)) => r.mode,
            (ModeChoice::Wallpaper, None) => ThemeMode::Dark,
        })
    };
    let accent = ask.accent.map(|a| match (a, reading) {
        (AccentChoice::Colour(c), _) => Accent::Colour(c),
        (AccentChoice::Wallpaper, Some(r)) => Accent::Colour(r.accent),
        (AccentChoice::Wallpaper, None) | (AccentChoice::Automatic, _) => Accent::Automatic,
    });
    Ok(ThemeChange {
        plan: ThemePlan {
            apps: mode(ask.apps),
            system: mode(ask.system),
            accent,
            accent_on_taskbar: ask.accent_on_taskbar,
            accent_on_title_bars: ask.accent_on_title_bars,
        },
        wallpaper,
    })
}

/// Changes the theme. Returns the state it replaced.
pub fn apply_theme(plan: &ThemePlan) -> Result<ThemeBefore, SceneError> {
    theme::apply(plan)
}

#[cfg(test)]
mod tests {
    use winmcp_core::Rect;

    use super::*;

    fn monitor() -> Monitor {
        let rect = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        Monitor {
            index: 0,
            device_path: String::new(),
            name: String::new(),
            primary: true,
            rect,
            work_area: rect,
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

    #[test]
    fn places() {
        let ms = [monitor()];
        assert_eq!(
            to_screen(Place::At { x: 5, y: 6 }, &ms, GRID).unwrap(),
            (5, 6)
        );
        assert!(matches!(
            to_screen(Place::At { x: -5, y: 6 }, &ms, GRID),
            Err(SceneError::OffScreen(-5, 6))
        ));
        let cell = |monitor, column, row| {
            Place::Cell(GridCell {
                monitor,
                column,
                row,
            })
        };
        assert_eq!(to_screen(cell(0, 2, 3), &ms, GRID).unwrap(), (150, 300));
        assert!(matches!(
            to_screen(cell(1, 0, 0), &ms, GRID),
            Err(SceneError::NoMonitor(1))
        ));
        let err = to_screen(cell(0, 99, 0), &ms, GRID).unwrap_err();
        assert_eq!(
            err.to_string(),
            "column 99, row 0 is outside monitor 0, which has columns 0 to 24 and rows 0 to 9"
        );
    }

    /// Reads the real wallpaper's colours, and changes nothing.
    #[test]
    fn reads_the_real_wallpaper() {
        let change = plan_theme(ThemeAsk {
            apps: Some(ModeChoice::Wallpaper),
            accent: Some(AccentChoice::Wallpaper),
            ..ThemeAsk::default()
        });
        match change {
            Ok(c) => {
                assert!(c.plan.apps.is_some());
                assert!(matches!(c.plan.accent, Some(Accent::Colour(_))));
                eprintln!("{:?} from {:?}", c.plan, c.wallpaper);
            }
            // a desktop with a plain colour has nothing to read
            Err(SceneError::NoWallpaper) => {}
            Err(e) => panic!("{e}"),
        }
    }

    /// Reads the real desktop, and changes nothing.
    #[test]
    fn reads_the_real_scene() {
        let _ = unsafe {
            windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
                windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
        };
        let SceneRead { scene, notes } = read().unwrap_or_else(|e| panic!("{e}"));
        assert!(!scene.monitors.is_empty());
        assert_eq!(scene.monitors.iter().filter(|m| m.primary).count(), 1);
        for m in &scene.monitors {
            assert!(!m.device_path.is_empty(), "no device path: {m:?}");
        }
        let count = scene.monitors.len() as u32;
        for icon in &scene.icons.icons {
            if let Some(c) = icon.cell {
                assert!(c.monitor < count, "{icon:?}");
            }
        }
        eprintln!("{scene:#?}\nnotes: {notes:?}");
    }
}
