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
use winmcp_core::{GridCell, SettingKind, ThemeMode, WallpaperPosition};
use winmcp_world::history::{self, History, Undo};
use winmcp_world::scene::colour;
use winmcp_world::scene::theme::Accent;
use winmcp_world::scene::{self, AccentChoice, ModeChoice, MovePlan, Place, ThemeAsk};

use crate::tool::{ToolError, blocking, fail, finish};

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArrangeKind {
    /// Move desktop icons. Give `moves`.
    MoveIcons,
    /// Set the wallpaper of monitors. Give `wallpapers`, `position` or
    /// `background`.
    SetWallpaper,
    /// Set light or dark mode and the accent colour. Give `apps`, `system`,
    /// `accent`, `accent_on_taskbar` or `accent_on_title_bars`.
    SetTheme,
    /// Undo the last change, or every change back to `change`.
    Undo,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ModeArg {
    Light,
    Dark,
    /// Light for a bright wallpaper on the primary monitor, dark otherwise.
    Wallpaper,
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
    /// For `set_theme`: the mode of apps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ModeArg")]
    pub apps: Option<ModeArg>,
    /// For `set_theme`: the mode of Windows itself: the taskbar, Start and
    /// the notification area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ModeArg")]
    pub system: Option<ModeArg>,
    /// For `set_theme`: `#rrggbb`, `wallpaper` for the main colour of the
    /// primary monitor's wallpaper, or `auto` to let Windows pick it from the
    /// wallpaper now and on every wallpaper change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub accent: Option<String>,
    /// For `set_theme`: show the accent on Start and the taskbar. Windows
    /// shows it only while `system` is dark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub accent_on_taskbar: Option<bool>,
    /// For `set_theme`: show the accent on window title bars and borders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub accent_on_title_bars: Option<bool>,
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
        ArrangeKind::SetTheme => set_theme(broker, history, args).await,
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
    for kind in SettingKind::ALL {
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

fn mode_choice(m: ModeArg) -> ModeChoice {
    match m {
        ModeArg::Light => ModeChoice::Fixed(ThemeMode::Light),
        ModeArg::Dark => ModeChoice::Fixed(ThemeMode::Dark),
        ModeArg::Wallpaper => ModeChoice::Wallpaper,
    }
}

fn accent_choice(s: &str) -> Result<AccentChoice, ToolError> {
    match s {
        "wallpaper" => Ok(AccentChoice::Wallpaper),
        "auto" => Ok(AccentChoice::Automatic),
        _ => colour::parse_hex(s)
            .map(AccentChoice::Colour)
            .ok_or_else(|| {
                ToolError::BadArgs(format!(
                    "`{s}` is not an accent. Use #rrggbb, `wallpaper` or `auto`"
                ))
            }),
    }
}

fn mode_name(m: ThemeMode) -> &'static str {
    match m {
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    }
}

fn describe_theme(change: &scene::ThemeChange) -> String {
    let p = &change.plan;
    let mut parts = Vec::new();
    match (p.apps, p.system) {
        (Some(a), Some(s)) if a == s => {
            parts.push(format!("apps and Windows to {} mode", mode_name(a)))
        }
        (a, s) => {
            if let Some(a) = a {
                parts.push(format!("apps to {} mode", mode_name(a)));
            }
            if let Some(s) = s {
                parts.push(format!("Windows to {} mode", mode_name(s)));
            }
        }
    }
    match p.accent {
        Some(Accent::Colour(c)) => {
            parts.push(format!("the accent colour to {}", colour::to_hex(c)))
        }
        Some(Accent::Automatic) => {
            parts.push("the accent colour to follow the wallpaper, picked by Windows".into())
        }
        None => {}
    }
    for (on, place) in [
        (p.accent_on_taskbar, "Start and the taskbar"),
        (p.accent_on_title_bars, "title bars"),
    ] {
        match on {
            Some(true) => parts.push(format!("the accent on {place}")),
            Some(false) => parts.push(format!("no accent on {place}")),
            None => {}
        }
    }
    let mut what = format!("Set {}.", parts.join(", "));
    if let Some(w) = &change.wallpaper {
        what.push_str(&format!(" The colours come from {}.", w.display()));
    }
    what
}

async fn set_theme(
    broker: &Broker,
    history: History,
    args: ArrangeArgs,
) -> Result<CallToolResult, ErrorData> {
    let audit = "arrange set_theme".to_owned();
    let accent = match args.accent.as_deref().map(accent_choice).transpose() {
        Ok(a) => a,
        Err(e) => return fail(broker, None, audit, e),
    };
    let ask = ThemeAsk {
        apps: args.apps.map(mode_choice),
        system: args.system.map(mode_choice),
        accent,
        accent_on_taskbar: args.accent_on_taskbar,
        accent_on_title_bars: args.accent_on_title_bars,
    };
    if ask == ThemeAsk::default() {
        return fail(
            broker,
            None,
            audit,
            ToolError::BadArgs(
                "set_theme needs `apps`, `system`, `accent`, `accent_on_taskbar` or \
                 `accent_on_title_bars`"
                    .into(),
            ),
        );
    }
    let change = match blocking(move || Ok(scene::plan_theme(ask)?)).await {
        Ok(c) => c,
        Err(e) => return fail(broker, None, audit, e),
    };
    let what = describe_theme(&change);
    let audit = format!("arrange: {what}");
    if let Err(e) = broker.authorize_setting(SettingKind::Theme, &what).await {
        return fail(broker, None, audit, e);
    }

    let res = blocking(move || {
        let before = scene::apply_theme(&change.plan)?;
        let kept = history.push(SettingKind::Theme, &what, Undo::Theme(before));
        let mut text = vec![format!("Done. {what}")];
        let theme = scene::theme::read();
        if theme.accent_on_taskbar && theme.system == ThemeMode::Light {
            text.push(
                "Windows shows the accent on the taskbar only in dark mode, so it is hidden \
                 while Windows is light."
                    .into(),
            );
        }
        text.push(undo_line(kept));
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
    fn accents() {
        assert_eq!(accent_choice("wallpaper").unwrap(), AccentChoice::Wallpaper);
        assert_eq!(accent_choice("auto").unwrap(), AccentChoice::Automatic);
        assert_eq!(
            accent_choice("#0078d4").unwrap(),
            AccentChoice::Colour([0, 0x78, 0xd4])
        );
        assert!(accent_choice("blue").is_err());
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
