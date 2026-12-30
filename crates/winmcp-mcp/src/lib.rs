//! The MCP surface: the tools Claude calls.
//!
//! Each tool is a semantic intent. The resolve-and-gate step that picks an
//! action tier and checks the grant sits behind these handlers. See "Action
//! resolution tiers" in the whitepaper.

mod capture;

use std::sync::Arc;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::stdio;
use rmcp::{ErrorData, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use winmcp_broker::Broker;

pub use capture::CaptureArgs;

const INSTRUCTIONS: &str = "WinMCP works on the person's own Windows desktop, in the \
background. Call `capture` without a window to list the windows, then call it with a \
window id and mode `elements` to see what you can act on. Every high-risk action needs \
the person's consent.";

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
        an element map, or both. Leave out `window` to get the list with each window's \
        id. The element map is the default mode, because you act on elements, not pixels. \
        Element and window rects are in screen pixels."
    )]
    async fn capture(
        &self,
        Parameters(args): Parameters<CaptureArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        capture::capture(&self.broker, args).await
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
