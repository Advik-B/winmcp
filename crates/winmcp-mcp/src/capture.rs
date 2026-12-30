//! The `capture` tool: the window list, frames and element maps.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use schemars::JsonSchema;
use serde::Deserialize;
use winmcp_broker::Broker;
use winmcp_core::{CaptureMode, FrameInfo, Source, WindowInfo};
use winmcp_world::map::{self, MapResult};
use winmcp_world::{frame, inventory};

use crate::tool::{ToolError, VISION_TIMEOUT, blocking, blocking_for, finish};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CaptureArgs {
    /// `elements` (the default) to act on the app, `frame` to see pixels, or
    /// `annotated` for a frame with each element's box and id drawn on it.
    #[serde(default)]
    pub mode: CaptureMode,
    /// The window id from the window list, such as `0x1a2b`. Leave it out to
    /// list the windows you can capture.
    // a plain string in the schema: some clients reject a ["string", "null"] type
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub window: Option<String>,
    /// Limit the element map to one sense: `uia`, `com` or `vision`. Leave it
    /// out to let WinMCP pick: UIA, plus COM where an app has it, plus vision
    /// when the result is thin.
    // a plain enum in the schema, for the same reason as window
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Source")]
    pub source: Option<Source>,
}

struct Shot {
    info: FrameInfo,
    base64: String,
}

pub async fn capture(broker: &Broker, args: CaptureArgs) -> Result<CallToolResult, ErrorData> {
    let Some(id) = args.window else {
        let res = blocking(|| Ok(inventory::list())).await;
        return finish(broker, None, "capture list".into(), res, |windows| {
            Ok(vec![ContentBlock::json(windows)?])
        });
    };

    let mode = match args.mode {
        CaptureMode::Frame => "frame",
        CaptureMode::Elements => "elements",
        CaptureMode::Annotated => "annotated",
    };
    let action = format!("capture {mode} {id}");
    let source = args.source;
    // no grant: the person decided that seeing is free and acting is not

    match args.mode {
        CaptureMode::Frame => {
            let res = blocking(move || grab(&id)).await;
            finish(broker, None, action, res, frame_blocks)
        }
        CaptureMode::Elements => {
            // the vision fallback may run, and its first run loads the models
            let res = blocking_for(VISION_TIMEOUT, move || elements(&id, source)).await;
            finish(broker, None, action, res, map_blocks)
        }
        CaptureMode::Annotated => {
            let res = blocking_for(VISION_TIMEOUT, move || annotated(&id, source)).await;
            finish(broker, None, action, res, |(shot, result)| {
                let mut blocks = frame_blocks(shot)?;
                blocks.extend(map_blocks(result)?);
                Ok(blocks)
            })
        }
    }
}

fn grab(id: &str) -> Result<Shot, ToolError> {
    let (hwnd, window) = inventory::resolve(id)?;
    let img = frame::grab(hwnd)?;
    let png = frame::encode_png(&img, frame::MAX_EDGE)?;
    Ok(shot(window, png))
}

fn elements(id: &str, source: Option<Source>) -> Result<MapResult, ToolError> {
    let (hwnd, window) = inventory::resolve(id)?;
    Ok(map::element_map(hwnd, window, source, None)?)
}

/// One frame, and the map built from that same frame, so the marks, the
/// image and the map all show one moment.
fn annotated(id: &str, source: Option<Source>) -> Result<(Shot, MapResult), ToolError> {
    let (hwnd, window) = inventory::resolve(id)?;
    let img = frame::grab(hwnd)?;
    let result = map::element_map(hwnd, window.clone(), source, Some(&img))?;
    let png = frame::encode_marked(&img, frame::MAX_EDGE, &result.map.elements, window.rect)?;
    Ok((shot(window, png), result))
}

fn shot(window: WindowInfo, png: frame::Png) -> Shot {
    Shot {
        info: FrameInfo {
            window,
            width: png.width,
            height: png.height,
            scale: png.scale,
        },
        base64: STANDARD.encode(png.bytes),
    }
}

fn frame_blocks(shot: Shot) -> Result<Vec<ContentBlock>, ErrorData> {
    Ok(vec![
        ContentBlock::image(shot.base64, "image/png"),
        ContentBlock::json(shot.info)?,
    ])
}

fn map_blocks(result: MapResult) -> Result<Vec<ContentBlock>, ErrorData> {
    let mut blocks = vec![ContentBlock::json(result.map)?];
    if let Some(note) = result.note {
        blocks.push(ContentBlock::text(note));
    }
    Ok(blocks)
}
