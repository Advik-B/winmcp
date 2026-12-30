//! The MCP surface: the tools Claude calls.
//!
//! Each tool is a semantic intent. The resolve-and-gate step that picks an
//! action tier and checks the grant sits behind these handlers. See "Action
//! resolution tiers" in the whitepaper.

mod act;
mod capture;
mod tool;

use std::sync::Arc;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::stdio;
use rmcp::{ErrorData, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use winmcp_broker::Broker;

pub use act::{ActArgs, ActKind};
pub use capture::CaptureArgs;

const INSTRUCTIONS: &str = "WinMCP works on the person's own Windows desktop, in the \
background. Call `capture` without a window to list the windows, then call it with a \
window id and mode `elements` to see what you can act on. Element ids start with `e` \
(UI Automation), `c` (COM) or `v` (vision: read from the pixels, with a confidence). \
Only `e` elements can be acted on for now. Mode `annotated` draws each id on the image. \
Capturing is free. The first `act` on a window asks the person, and later ones on that \
window do not. If a call says the person paused WinMCP, they pressed Esc or clicked the \
shield: stop and wait for them.";

#[derive(Clone)]
pub struct WinMcp {
    broker: Arc<Broker>,
}

#[tool_router]
impl WinMcp {
    pub fn new(broker: Arc<Broker>) -> Self {
        Self { broker }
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
