use std::sync::Arc;

use rmcp::model::{CallToolRequestParams, ClientConfig};
use rmcp::service::RunningService;
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::json;
use winmcp_broker::{Broker, MemoryAudit};
use winmcp_core::Outcome;
use winmcp_mcp::WinMcp;

#[derive(Default)]
struct Client;

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
}

async fn connect(
    audit: Arc<MemoryAudit>,
) -> anyhow::Result<(
    RunningService<RoleClient, Client>,
    tokio::task::JoinHandle<anyhow::Result<()>>,
)> {
    let (server_io, client_io) = tokio::io::duplex(4096);
    let server = WinMcp::new(Arc::new(Broker::new(audit)));
    let handle = tokio::spawn(async move {
        server.serve(server_io).await?.waiting().await?;
        anyhow::Ok(())
    });
    let client = Client.serve(client_io).await?;
    Ok((client, handle))
}

#[tokio::test]
async fn lists_capture_with_its_modes() -> anyhow::Result<()> {
    let (client, server) = connect(Arc::default()).await?;

    let info = client.peer_info().expect("no server info");
    let name = info.server_info.as_ref().map(|s| s.name.as_str());
    assert_eq!(name, Some("winmcp"));

    let tools = client.list_all_tools().await?;
    let capture = tools
        .iter()
        .find(|t| t.name == "capture")
        .expect("no capture tool");
    let schema = serde_json::to_string(&capture.input_schema)?;
    for mode in ["frame", "elements", "annotated"] {
        assert!(
            schema.contains(&format!("\"{mode}\"")),
            "{mode} missing from {schema}"
        );
    }
    assert!(!schema.contains("null"), "window is nullable: {schema}");

    client.cancel().await?;
    server.await??;
    Ok(())
}

#[tokio::test]
async fn capture_is_refused_and_audited() -> anyhow::Result<()> {
    let audit = Arc::new(MemoryAudit::default());
    let (client, server) = connect(audit.clone()).await?;

    let args = json!({ "mode": "frame" }).as_object().cloned();
    let mut params = CallToolRequestParams::new("capture");
    params.arguments = args;
    let res = client.call_tool(params).await?;
    assert_eq!(res.is_error, Some(true));

    let entries = audit.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, "capture Frame");
    assert!(matches!(entries[0].outcome, Outcome::Failed(_)));

    client.cancel().await?;
    server.await??;
    Ok(())
}
