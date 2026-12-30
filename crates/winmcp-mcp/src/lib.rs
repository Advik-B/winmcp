//! The MCP surface: the tools Claude calls.
//!
//! Each tool is a semantic intent. The resolve-and-gate step that picks an
//! action tier and checks the grant sits behind these handlers. See "Action
//! resolution tiers" in the whitepaper.

mod act;
mod arrange;
mod capture;
mod desktop;
mod tool;

use std::sync::Arc;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::stdio;
use rmcp::{ErrorData, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use winmcp_broker::Broker;
use winmcp_world::history::History;

pub use act::{ActArgs, ActKind};
pub use arrange::{ArrangeArgs, ArrangeKind, IconMove, WallpaperSet};
pub use capture::CaptureArgs;

const INSTRUCTIONS: &str = "WinMCP works on the person's own Windows desktop, in the \
background. Call `capture` without a window to list the windows, then call it with a \
window id and mode `elements` to see what you can act on. Element ids start with `e` \
(UI Automation), `c` (COM) or `v` (vision: read from the pixels, with a confidence). \
Only `e` elements can be acted on for now. Mode `annotated` draws each id on the image. \
Capturing is free. The first `act` on a window asks the person, and later ones on that \
window do not. If a call says the person paused WinMCP, they pressed Esc or clicked the \
shield: stop and wait for them. \
For the desktop itself, call `desktop`: the monitors, each one's wallpaper, and the icons, each \
with a pixel rect and a grid cell. `arrange` moves icons, sets wallpapers, sets light or dark mode and the accent colour, \
and undoes changes. \
The first change of each kind asks the person. Grid cell to pixels: x = work_area.x + \
margin.width + column * cell.width, y = work_area.y + margin.height + row * cell.height.";

#[derive(Clone)]
pub struct WinMcp {
    broker: Arc<Broker>,
    history: History,
}

#[tool_router]
impl WinMcp {
    pub fn new(broker: Arc<Broker>) -> Self {
        Self::with_history(broker, History::default())
    }

    /// A server whose undo history lives somewhere else, for tests.
    pub fn with_history(broker: Arc<Broker>, history: History) -> Self {
        Self { broker, history }
    }

    #[tool(
        description = "List the windows, or capture one as a frame (an image), \
        an element map, or both (`annotated`: the frame with each element's box and id \
        drawn on it). Leave out `window` to get the list with each window's id. The element \
        map is the default mode, because you act on elements, not pixels. It comes from UI \
        Automation, plus COM where the app has it, plus vision (OCR and a box detector) when \
        the result is thin. Set `source` to use one sense only. Element and window rects are \
        in screen pixels."
    )]
    async fn capture(
        &self,
        Parameters(args): Parameters<CaptureArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        capture::capture(&self.broker, args).await
    }

    #[tool(
        description = "Act on one element of a window: invoke, set_value, toggle, \
        select, expand, collapse or scroll_into_view. Take the element id (an `e` id) from \
        the last `capture` of that window in mode `elements` or `annotated`. The first action on a \
        window asks the person to allow it. Nothing moves the cursor or takes focus."
    )]
    async fn act(
        &self,
        Parameters(args): Parameters<ActArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        act::act(&self.broker, args).await
    }

    #[tool(
        description = "Read the desktop: the monitors (each with its index, rect, work area \
        and wallpaper), the wallpaper position and background colour, the desktop icons, the theme \
        (light or dark mode and the accent colour), and the changes you can undo. Each icon has an id (`i3`), a `rect` in screen pixels, and the grid \
        `cell` that holds its centre: column = floor((centre x - work_area.x - margin.width) / \
        cell.width), and the same for rows. Icon ids hold until the next `desktop` call. Reading \
        is free."
    )]
    async fn desktop(&self) -> Result<CallToolResult, ErrorData> {
        desktop::desktop(&self.broker, self.history.clone()).await
    }

    #[tool(
        description = "Change the desktop. `move_icons` moves icons (ids from the last \
        `desktop` call). Give each move `x` and `y` (the icon cell's top-left in screen pixels), \
        or `monitor`, `column` and `row`. Cell to pixels: x = work_area.x + margin.width + \
        column * cell.width, y = work_area.y + margin.height + row * cell.height, with `cell` \
        and `margin` from the icon layout and `work_area` from the monitor. Example: work area \
        at (0, 0), margin 0x0, cell 75x100: column 2, row 3 is the pixel (150, 300). Columns and \
        rows count from 0. A move turns off auto-arrange and align to grid, or the icons would \
        not stay. `set_wallpaper` sets the image of each monitor, and the position and \
        background colour, which all monitors share. `set_theme` sets light or dark mode for \
        `apps` and for Windows itself (`system`), each `light`, `dark` or `wallpaper` (light for a \
        bright wallpaper). `accent` is `#rrggbb`, `wallpaper` (its main colour) or `auto` (Windows \
        picks it from the wallpaper, also later). `undo` puts back the last change, or every \
        change back to `change`. The first change of each kind asks the person."
    )]
    async fn arrange(
        &self,
        Parameters(args): Parameters<ArrangeArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        arrange::arrange(&self.broker, self.history.clone(), args).await
    }
}

#[tool_handler]
impl ServerHandler for WinMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("winmcp", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS.to_string())
    }
}

/// Serves MCP on stdin and stdout until the client disconnects.
pub async fn serve_stdio(broker: Arc<Broker>) -> anyhow::Result<()> {
    let service = WinMcp::new(broker).serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
