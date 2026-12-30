//! The MCP surface: the tools Claude calls.
//!
//! Each tool is a semantic intent. The resolve-and-gate step that picks an
//! action tier and checks the grant sits behind these handlers. See "Action
//! resolution tiers" in the whitepaper.

use std::sync::Arc;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::stdio;
use rmcp::{ErrorData, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use winmcp_broker::Broker;
use winmcp_core::{CaptureMode, Outcome};

const INSTRUCTIONS: &str = "WinMCP works on the person's own Windows desktop, in the \
background. Use `capture` with mode `elements` to see what you can act on. Every \
high-risk action needs the person's consent.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CaptureArgs {
    /// `elements` (the default) to act on the app, `frame` to see pixels, or
    /// `annotated` for both with shared element ids.
    #[serde(default)]
    pub mode: CaptureMode,
    /// The window to capture. Leave it out to list the windows you can capture.
    // a plain string in the schema: some clients reject a ["string", "null"] type
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub window: Option<String>,
}

#[derive(Clone)]
pub struct WinMcp {
    broker: Arc<Broker>,
}

#[tool_router]
impl WinMcp {
    pub fn new(broker: Arc<Broker>) -> Self {
        Self { broker }
    }

    #[tool(description = "Capture a window as a frame, an element map or both. \
        The element map is the default, because you act on elements, not pixels.")]
    async fn capture(
        &self,
        Parameters(args): Parameters<CaptureArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        // TODO: resolve the window and check the grant once the world model has an inventory
        let msg = "capture is not implemented yet";
        self.broker.record(
            None,
            format!("capture {:?}", args.mode),
            Outcome::Failed(msg.into()),
        );
        Ok(CallToolResult::error(vec![ContentBlock::text(msg)]))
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
