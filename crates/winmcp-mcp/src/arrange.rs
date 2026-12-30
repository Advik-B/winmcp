//! The `arrange` tool: changes to the desktop. Each change is a system-setting
//! change, so it goes through the setting gate, and each one keeps the state
//! it replaced in the undo history.
//!
//! Everything is checked before the person is asked, so a bad call never
//! opens a prompt.

use std::path::PathBuf;

use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use schemars::JsonSchema;
use serde::Deserialize;
use winmcp_broker::Broker;
use winmcp_core::{GridCell, SettingKind, WallpaperPosition};
use winmcp_world::history::{self, History, Undo};
use winmcp_world::scene::{self, MovePlan, Place};

use crate::tool::{ToolError, blocking, fail, finish};

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArrangeKind {
    /// Move desktop icons. Give `moves`.
    MoveIcons,
    /// Set the wallpaper of monitors. Give `wallpapers`, `position` or
    /// `background`.
    SetWallpaper,
    /// Undo the last change, or every change back to `change`.
    Undo,
}

/// One icon move. Give `x` and `y`, or `monitor`, `column` and `row`.
/// Cell to pixels: x = work_area.x + margin.width + column * cell.width,
/// y = work_area.y + margin.height + row * cell.height, with `cell` and
/// `margin` from the `desktop` icon layout and `work_area` from the monitor.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct IconMove {
    /// The icon id from the last `desktop` call, such as `i3`.
    pub icon: String,
    /// The screen x of the icon cell's top-left, in pixels.
    // plain types in the schema: some clients reject a ["integer", "null"] type
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "i32")]
    pub x: Option<i32>,
    /// The screen y of the icon cell's top-left, in pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "i32")]
    pub y: Option<i32>,
    /// The monitor index for a grid cell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u32")]
    pub monitor: Option<u32>,
    /// The grid column, from 0 at the left of the monitor's work area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "i32")]
    pub column: Option<i32>,
    /// The grid row, from 0 at the top of the monitor's work area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "i32")]
    pub row: Option<i32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WallpaperSet {
    /// The monitor index from `desktop`.
    pub monitor: u32,
    /// The full path of a .jpg, .jpeg, .png, .bmp, .gif, .tif or .tiff file.
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ArrangeArgs {
    pub action: ArrangeKind,
    /// For `move_icons`: the icons and where each goes. Each move gives `x`
    /// and `y` in screen pixels, or `monitor`, `column` and `row`. Cell to
    /// pixels: x = work_area.x + margin.width + column * cell.width, y =
    /// work_area.y + margin.height + row * cell.height.
    #[serde(default)]
    pub moves: Vec<IconMove>,
    /// For `set_wallpaper`: the image for each monitor.
    #[serde(default)]
    pub wallpapers: Vec<WallpaperSet>,
    /// For `set_wallpaper`: how the image fills each monitor. It applies to
    /// all monitors. Leave it out to keep it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WallpaperPosition")]
    pub position: Option<WallpaperPosition>,
    /// For `set_wallpaper`: the colour around the image, as `#rrggbb`. Leave
    /// it out to keep it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub background: Option<String>,
    /// For `undo`: the change id from `desktop`, such as `u3`. Undoes it and
    /// every later change. Leave it out to undo the last change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub change: Option<String>,
}

pub async fn arrange(
    broker: &Broker,
    history: History,
    args: ArrangeArgs,
) -> Result<CallToolResult, ErrorData> {
    match args.action {
        ArrangeKind::MoveIcons => move_icons(broker, history, args.moves).await,
        ArrangeKind::SetWallpaper => set_wallpaper(broker, history, args).await,
        ArrangeKind::Undo => undo(broker, history, args.change).await,
    }
}

fn place(m: &IconMove) -> Result<Place, ToolError> {
    match (m.x, m.y, m.monitor, m.column, m.row) {
        (Some(x), Some(y), None, None, None) => Ok(Place::At { x, y }),
        (None, None, Some(monitor), Some(column), Some(row)) => Ok(Place::Cell(GridCell {
            monitor,
            column,
            row,
        })),
        _ => Err(ToolError::BadArgs(format!(
            "the move of {} needs either `x` and `y`, or `monitor`, `column` and `row`, \
             and not both",
            m.icon
        ))),
    }
}

/// "a, b and c", with at most a few names.
fn names(list: &[String]) -> String {
    const SHOW: usize = 5;
    let mut shown: Vec<&str> = list.iter().take(SHOW).map(String::as_str).collect();
    let more = list.len().saturating_sub(SHOW);
    let more_text = format!("{more} more");
    if more > 0 {
        shown.push(&more_text);
    }
    match shown.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => (*last).to_owned(),
        None => String::new(),
    }
}

fn describe_moves(plan: &MovePlan) -> String {
    let n = plan.names.len();
    let mut what = format!(
        "Move {} desktop icon{}: {}.",
        n,
        if n == 1 { "" } else { "s" },
        names(&plan.names)
    );
    if plan.clears_flags {
        what.push_str(" This turns off auto-arrange and align to grid, so the icons stay put.");
    }
    what
}

async fn move_icons(
    broker: &Broker,
    history: History,
    moves: Vec<IconMove>,
) -> Result<CallToolResult, ErrorData> {
    let audit = "arrange move_icons".to_owned();
    if moves.is_empty() {
        return fail(
            broker,
            None,
            audit,
            ToolError::BadArgs("move_icons needs `moves`".into()),
        );
    }
    let places = match moves
        .iter()
        .map(|m| Ok((m.icon.clone(), place(m)?)))
        .collect::<Result<Vec<_>, ToolError>>()
    {
        Ok(p) => p,
        Err(e) => return fail(broker, None, audit, e),
    };
    let plan = match blocking(move || Ok(scene::plan_moves(&places)?)).await {
        Ok(p) => p,
        Err(e) => return fail(broker, None, audit, e),
    };
    let what = describe_moves(&plan);
    let audit = format!("arrange: {what}");
    if let Err(e) = broker
        .authorize_setting(SettingKind::DesktopIcons, &what)
        .await
    {
        return fail(broker, None, audit, e);
    }

    let res = blocking(move || {
        let (before, landed) = scene::apply_moves(&plan)?;
        let kept = history.push(SettingKind::DesktopIcons, &what, Undo::Icons(before));
        let mut text: Vec<String> = landed
            .iter()
            .map(|l| format!("{} is at ({}, {}).", l.name, l.x, l.y))
            .collect();
        text.push(undo_line(kept));
        Ok(text.join(" "))
    })
    .await;
    finish(broker, None, audit, res, |text| {
        Ok(vec![ContentBlock::text(text)])
    })
}

fn undo_line(kept: Result<String, history::HistoryError>) -> String {
    match kept {
        Ok(id) => format!("Undo it with action `undo` and change `{id}`."),
        Err(e) => format!("The change was made, but it cannot be undone: {e}."),
    }
}

async fn set_wallpaper(
    broker: &Broker,
    history: History,
    args: ArrangeArgs,
) -> Result<CallToolResult, ErrorData> {
    let audit = "arrange set_wallpaper".to_owned();
    if args.wallpapers.is_empty() && args.position.is_none() && args.background.is_none() {
        return fail(
            broker,
            None,
            audit,
            ToolError::BadArgs(
                "set_wallpaper needs `wallpapers`, `position` or `background`".into(),
            ),
        );
    }
    let set: Vec<(u32, PathBuf)> = args
        .wallpapers
        .iter()
        .map(|w| (w.monitor, PathBuf::from(&w.path)))
        .collect();
    let (position, background) = (args.position, args.background.clone());
    let plan = match blocking(move || {
        Ok(scene::plan_wallpapers(
            &set,
            position,
            background.as_deref(),
        )?)
    })
    .await
    {
        Ok(p) => p,
        Err(e) => return fail(broker, None, audit, e),
    };

    let mut parts: Vec<String> = plan
        .set
        .iter()
        .map(|(i, _, image)| format!("monitor {i} to {}", image.display()))
        .collect();
    if let Some(p) = args.position {
        parts.push(format!(
            "the position to {}",
            serde_json::json!(p).as_str().unwrap_or("?")
        ));
    }
    if let Some(b) = &args.background {
        parts.push(format!("the background colour to {b}"));
    }
    let what = format!("Set {}.", parts.join(", "));
    let audit = format!("arrange: {what}");
    if let Err(e) = broker
        .authorize_setting(SettingKind::Wallpaper, &what)
        .await
    {
        return fail(broker, None, audit, e);
    }

    let res = blocking(move || {
        let (before, notes) = scene::apply_wallpapers(&plan, history.images().as_deref())?;
        let kept = history.push(SettingKind::Wallpaper, &what, Undo::Wallpaper(before));
        let mut text = vec!["Done.".to_owned()];
        text.extend(notes);
        text.push(undo_line(kept));
        Ok(text.join(" "))
    })
    .await;
    finish(broker, None, audit, res, |text| {
        Ok(vec![ContentBlock::text(text)])
    })
}

async fn undo(
    broker: &Broker,
    history: History,
    change: Option<String>,
) -> Result<CallToolResult, ErrorData> {
    let audit = format!("arrange undo {}", change.as_deref().unwrap_or("last"));
    let h = history.clone();
    let pending = match blocking(move || Ok(h.pending(change.as_deref())?)).await {
        Ok(p) => p,
        Err(e) => return fail(broker, None, audit, e),
    };

    // one gate per kind of setting the undo touches
    for kind in [SettingKind::DesktopIcons, SettingKind::Wallpaper] {
        if !pending.iter().any(|c| c.setting == kind) {
            continue;
        }
        let whats: Vec<String> = pending
            .iter()
            .filter(|c| c.setting == kind)
            .map(|c| format!("{} ({})", c.what, c.id))
            .collect();
        let what = format!("Undo: {}", whats.join(" "));
        if let Err(e) = broker.authorize_setting(kind, &what).await {
            return fail(broker, None, audit, e);
        }
    }

    let res = blocking(move || {
        let mut text = Vec::new();
        for (i, c) in pending.iter().enumerate() {
            let restored = history::undo(c)
                .map_err(|e| ToolError::Partial(format!("{} {e}", undone(&text))))?;
            text.push(format!("Undid {}: {}", c.id, c.what));
            text.extend(restored.notes);
            if restored.retry {
                // the rest of the stack waits, or a retry of this change
                // would lay its old state over theirs
                text.push(format!(
                    "{} stays in the history, so you can undo it again to finish it.",
                    c.id
                ));
                if let Some(next) = pending.get(i + 1) {
                    text.push(format!("The undo stopped before {}.", next.id));
                }
                break;
            }
            history.forget(&c.id)?;
        }
        Ok(text.join(" "))
    })
    .await;
    finish(broker, None, audit, res, |text| {
        Ok(vec![ContentBlock::text(text)])
    })
}

/// What an undo did before it failed.
fn undone(text: &[String]) -> String {
    if text.is_empty() {
        "The undo failed:".into()
    } else {
        format!("{} Then the undo failed:", text.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mv(x: Option<i32>, y: Option<i32>, cell: Option<(u32, i32, i32)>) -> IconMove {
        IconMove {
            icon: "i1".into(),
            x,
            y,
            monitor: cell.map(|c| c.0),
            column: cell.map(|c| c.1),
            row: cell.map(|c| c.2),
        }
    }

    #[test]
    fn a_move_needs_one_kind_of_place() {
        assert_eq!(
            place(&mv(Some(1), Some(2), None)).unwrap(),
            Place::At { x: 1, y: 2 }
        );
        assert!(matches!(
            place(&mv(None, None, Some((0, 2, 3)))).unwrap(),
            Place::Cell(GridCell {
                monitor: 0,
                column: 2,
                row: 3
            })
        ));
        assert!(place(&mv(Some(1), None, None)).is_err());
        assert!(place(&mv(Some(1), Some(2), Some((0, 2, 3)))).is_err());
        assert!(place(&mv(None, None, None)).is_err());
    }

    #[test]
    fn names_are_short() {
        let n = |v: &[&str]| names(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(n(&["a"]), "a");
        assert_eq!(n(&["a", "b"]), "a and b");
        assert_eq!(n(&["a", "b", "c"]), "a, b and c");
        assert_eq!(
            n(&["a", "b", "c", "d", "e", "f", "g"]),
            "a, b, c, d, e and 2 more"
        );
    }
}
