use std::sync::Arc;

use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use winmcp_broker::{Broker, MemoryAudit};

/// Consent-gated computer use for Windows, over MCP.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Serve MCP on stdin and stdout. This is the default.
    Serve,
    /// Open the control window.
    Ui,
}

fn main() -> anyhow::Result<()> {
    // window rects, UIA rects and captured frames must all be in physical
    // pixels, or they disagree on scaled displays. Fails if a manifest or
    // the UI toolkit set it already, which is fine.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // stdout is the MCP channel, so logs must go to stderr
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("warn,winmcp=info")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    match Cli::parse().command.unwrap_or(Command::Serve) {
        Command::Serve => serve(),
        Command::Ui => {
            let broker = Arc::new(Broker::new(Arc::new(MemoryAudit::default())));
            Ok(winmcp_ui::run_control_window(broker)?)
        }
    }
}

#[tokio::main]
async fn serve() -> anyhow::Result<()> {
    let broker = Arc::new(Broker::new(Arc::new(MemoryAudit::default())));
    tracing::info!("serving MCP on stdio");
    winmcp_mcp::serve_stdio(broker).await
}
