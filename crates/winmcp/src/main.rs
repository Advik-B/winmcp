use std::sync::Arc;

use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use winmcp_broker::{Broker, MemoryAudit};
use winmcp_shield::ShieldService;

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

/// One broker process: the MCP server on its own thread, the shields and the
/// Esc handoff on theirs, and the tray and prompts on the main thread, which
/// Slint wants. The process ends when the MCP client disconnects, and the
/// session grants end with it.
fn serve() -> anyhow::Result<()> {
    let broker = Arc::new(Broker::new(Arc::new(MemoryAudit::default())));
    broker.set_approver(Arc::new(winmcp_ui::SlintApprover));

    let (on_click, on_gone) = (broker.clone(), broker.clone());
    let shields = ShieldService::start(
        // a click on a shield is a first Esc
        move |_target| {
            on_click.pause();
        },
        move |target| on_gone.forget_window(target),
    )?;
    broker.set_shields(shields);
    // without Esc the person cannot take back control, so do not serve
    winmcp_broker::handoff::start(broker.clone())?;

    let _ui = winmcp_ui::start(broker.clone())?;
    let mcp = std::thread::Builder::new()
        .name("winmcp-mcp".into())
        .spawn(move || {
            let res = tokio::runtime::Runtime::new()
                .map_err(anyhow::Error::from)
                .and_then(|rt| {
                    tracing::info!("serving MCP on stdio");
                    rt.block_on(winmcp_mcp::serve_stdio(broker))
                });
            winmcp_ui::quit();
            res
        })?;

    winmcp_ui::run_until_quit()?;
    mcp.join()
        .map_err(|_| anyhow::anyhow!("the MCP thread panicked"))?
}
