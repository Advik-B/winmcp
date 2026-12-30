//! The `desktop` tool: the scene graph of the desktop. Reading it is free,
//! like `capture`.

use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use winmcp_broker::Broker;
use winmcp_world::history::History;
use winmcp_world::scene;

use crate::tool::{blocking, finish};

pub async fn desktop(broker: &Broker, history: History) -> Result<CallToolResult, ErrorData> {
    let res = blocking(move || {
        let mut read = scene::read()?;
        // the server's own history, which tests point elsewhere
        read.scene.changes = history.list();
        Ok(read)
    })
    .await;
    finish(broker, None, "desktop".into(), res, |read| {
        let mut blocks = vec![ContentBlock::json(read.scene)?];
        if !read.notes.is_empty() {
            blocks.push(ContentBlock::text(read.notes.join(" ")));
        }
        Ok(blocks)
    })
}
