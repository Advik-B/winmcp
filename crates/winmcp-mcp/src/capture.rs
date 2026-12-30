//! The `capture` tool: the window list, frames and element maps.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use schemars::JsonSchema;
use serde::Deserialize;
use winmcp_broker::Broker;
use winmcp_core::{CaptureMode, Element, ElementMap, FrameInfo, Outcome};
use winmcp_world::frame::{self, FrameError};
use winmcp_world::inventory::{self, InventoryError};
use winmcp_world::uia::{self, UiaError};

/// A hung app can block UIA or WGC for good. The blocking thread then leaks,
/// but the server answers.
const TIMEOUT: Duration = Duration::from_secs(5);

const NO_TREE: &str = "This app exposes no UI Automation tree, so the element map \
is empty. The vision fallback is not built yet. Use mode `frame` to see the window.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CaptureArgs {
    /// `elements` (the default) to act on the app, `frame` to see pixels, or
    /// `annotated` for both with shared element ids.
    #[serde(default)]
    pub mode: CaptureMode,
    /// The window id from the window list, such as `0x1a2b`. Leave it out to
    /// list the windows you can capture.
    // a plain string in the schema: some clients reject a ["string", "null"] type
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub window: Option<String>,
}

#[derive(Debug, thiserror::Error)]
enum CaptureError {
    #[error(transparent)]
    Window(#[from] InventoryError),
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error(transparent)]
    Uia(#[from] UiaError),
    #[error("the capture took longer than {0:?}. The app may be hung")]
    Timeout(Duration),
    #[error("the capture crashed: {0}")]
    Crashed(String),
}

struct Shot {
    info: FrameInfo,
    base64: String,
}

pub async fn capture(broker: &Broker, args: CaptureArgs) -> Result<CallToolResult, ErrorData> {
    let Some(id) = args.window else {
        let res = blocking(|| Ok(inventory::list())).await;
        return finish(broker, "capture list".into(), res, |windows| {
            Ok(vec![ContentBlock::json(windows)?])
        });
    };

    let mode = match args.mode {
        CaptureMode::Frame => "frame",
        CaptureMode::Elements => "elements",
        CaptureMode::Annotated => "annotated",
    };
    let action = format!("capture {mode} {id}");
    // TODO: check the grant here once the approval prompt exists

    match args.mode {
        CaptureMode::Frame => {
            let res = blocking(move || grab(&id)).await;
            finish(broker, action, res, frame_blocks)
        }
        CaptureMode::Elements => {
            let res = blocking(move || map(&id)).await;
            finish(broker, action, res, map_blocks)
        }
        CaptureMode::Annotated => {
            // both at once, so the frame and the map show the same moment
            let id2 = id.clone();
            let (png, map) = tokio::join!(blocking(move || grab(&id)), blocking(move || map(&id2)));
            let res = png.and_then(|png| map.map(|map| (png, map)));
            finish(broker, action, res, |(png, map)| {
                let mut blocks = frame_blocks(png)?;
                blocks.extend(map_blocks(map)?);
                Ok(blocks)
            })
        }
    }
}

fn grab(id: &str) -> Result<Shot, CaptureError> {
    let (hwnd, window) = inventory::resolve(id)?;
    let img = frame::grab(hwnd)?;
    let png = frame::encode_png(&img, frame::MAX_EDGE)?;
    Ok(Shot {
        info: FrameInfo {
            window,
            width: png.width,
            height: png.height,
            scale: png.scale,
        },
        base64: STANDARD.encode(png.bytes),
    })
}

fn map(id: &str) -> Result<ElementMap, CaptureError> {
    let (hwnd, window) = inventory::resolve(id)?;
    let (elements, truncated) = uia::element_map(hwnd, id, uia::MAX_ELEMENTS)?;
    Ok(ElementMap {
        window,
        elements,
        truncated,
    })
}

fn frame_blocks(shot: Shot) -> Result<Vec<ContentBlock>, ErrorData> {
    Ok(vec![
        ContentBlock::image(shot.base64, "image/png"),
        ContentBlock::json(shot.info)?,
    ])
}

fn map_blocks(map: ElementMap) -> Result<Vec<ContentBlock>, ErrorData> {
    let thin = is_thin(&map.elements);
    let mut blocks = vec![ContentBlock::json(map)?];
    if thin {
        blocks.push(ContentBlock::text(NO_TREE));
    }
    Ok(blocks)
}

/// Only the window itself, or nothing at all.
fn is_thin(elements: &[Element]) -> bool {
    elements.len() <= 1
}

async fn blocking<T, F>(f: F) -> Result<T, CaptureError>
where
    F: FnOnce() -> Result<T, CaptureError> + Send + 'static,
    T: Send + 'static,
{
    match tokio::time::timeout(TIMEOUT, tokio::task::spawn_blocking(f)).await {
        Ok(Ok(res)) => res,
        Ok(Err(join)) => Err(CaptureError::Crashed(join.to_string())),
        Err(_) => Err(CaptureError::Timeout(TIMEOUT)),
    }
}

/// Audits the call and turns the result into the tool's answer. A failed
/// capture is a tool error, so Claude reads the reason.
fn finish<T>(
    broker: &Broker,
    action: String,
    res: Result<T, CaptureError>,
    blocks: impl FnOnce(T) -> Result<Vec<ContentBlock>, ErrorData>,
) -> Result<CallToolResult, ErrorData> {
    match res {
        Ok(v) => {
            broker.record(None, action, Outcome::Done);
            Ok(CallToolResult::success(blocks(v)?))
        }
        Err(e) => {
            let msg = e.to_string();
            broker.record(None, action, Outcome::Failed(msg.clone()));
            Ok(CallToolResult::error(vec![ContentBlock::text(msg)]))
        }
    }
}
