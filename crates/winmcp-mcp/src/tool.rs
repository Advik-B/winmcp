//! What the tools share: the error Claude reads, the blocking-call timeout,
//! and auditing every call.

use std::time::Duration;

use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use winmcp_broker::{Broker, Refusal};
use winmcp_core::{CapabilityId, Outcome};
use winmcp_world::frame::FrameError;
use winmcp_world::history::HistoryError;
use winmcp_world::inventory::InventoryError;
use winmcp_world::map::MapError;
use winmcp_world::scene::SceneError;
use winmcp_world::uia::UiaError;

/// A hung app can block UIA or WGC for good. The blocking thread then leaks,
/// but the server answers.
pub const TIMEOUT: Duration = Duration::from_secs(5);

/// For calls that may run the vision models. The first run loads them, which
/// takes a few seconds on its own.
pub const VISION_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error(transparent)]
    Window(#[from] InventoryError),
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error(transparent)]
    Uia(#[from] UiaError),
    #[error(transparent)]
    Map(#[from] MapError),
    #[error(transparent)]
    Scene(#[from] SceneError),
    #[error(transparent)]
    History(#[from] HistoryError),
    #[error(transparent)]
    Refused(#[from] Refusal),
    /// A change that failed part way, saying what it did first.
    #[error("{0}")]
    Partial(String),
    #[error("{0}")]
    BadArgs(String),
    #[error("the call took longer than {0:?}. The app may be hung")]
    Timeout(Duration),
    #[error("the call crashed: {0}")]
    Crashed(String),
}

pub async fn blocking<T, F>(f: F) -> Result<T, ToolError>
where
    F: FnOnce() -> Result<T, ToolError> + Send + 'static,
    T: Send + 'static,
{
    blocking_for(TIMEOUT, f).await
}

/// [`blocking`] with its own timeout.
pub async fn blocking_for<T, F>(timeout: Duration, f: F) -> Result<T, ToolError>
where
    F: FnOnce() -> Result<T, ToolError> + Send + 'static,
    T: Send + 'static,
{
    match tokio::time::timeout(timeout, tokio::task::spawn_blocking(f)).await {
        Ok(Ok(res)) => res,
        Ok(Err(join)) => Err(ToolError::Crashed(join.to_string())),
        Err(_) => Err(ToolError::Timeout(timeout)),
    }
}

/// Audits the call and turns the result into the tool's answer. A failed
/// call is a tool error, so Claude reads the reason.
pub fn finish<T>(
    broker: &Broker,
    cap: Option<CapabilityId>,
    action: String,
    res: Result<T, ToolError>,
    blocks: impl FnOnce(T) -> Result<Vec<ContentBlock>, ErrorData>,
) -> Result<CallToolResult, ErrorData> {
    match res {
        Ok(v) => {
            broker.record(cap, action, Outcome::Done);
            Ok(CallToolResult::success(blocks(v)?))
        }
        Err(e) => {
            let msg = e.to_string();
            let outcome = match e {
                ToolError::Refused(_) => Outcome::Refused(msg.clone()),
                _ => Outcome::Failed(msg.clone()),
            };
            broker.record(cap, action, outcome);
            Ok(CallToolResult::error(vec![ContentBlock::text(msg)]))
        }
    }
}

/// [`finish`] for a call that failed before it had anything to return.
pub fn fail(
    broker: &Broker,
    cap: Option<CapabilityId>,
    action: String,
    e: impl Into<ToolError>,
) -> Result<CallToolResult, ErrorData> {
    finish(broker, cap, action, Err::<(), _>(e.into()), |_| Ok(vec![]))
}
