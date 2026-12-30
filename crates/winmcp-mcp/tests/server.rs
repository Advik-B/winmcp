use std::sync::Arc;

use rmcp::model::{CallToolRequestParams, ClientConfig};
use rmcp::service::RunningService;
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::oneshot;
use winmcp_broker::{ApprovalRequest, Approver, Broker, Decision, MemoryAudit};
use winmcp_core::{Outcome, WindowInfo};
use winmcp_mcp::WinMcp;

#[derive(Default)]
struct Client;

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
}

type Connected = (
    RunningService<RoleClient, Client>,
    tokio::task::JoinHandle<anyhow::Result<()>>,
);

async fn connect(audit: Arc<MemoryAudit>) -> anyhow::Result<Connected> {
    connect_to(Arc::new(Broker::new(audit))).await
}

async fn connect_to(broker: Arc<Broker>) -> anyhow::Result<Connected> {
    let (server_io, client_io) = tokio::io::duplex(4096);
    let server = WinMcp::new(broker);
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

async fn call_capture(
    client: &RunningService<RoleClient, Client>,
    args: serde_json::Value,
) -> anyhow::Result<rmcp::model::CallToolResult> {
    let mut params = CallToolRequestParams::new("capture");
    params.arguments = args.as_object().cloned();
    Ok(client.call_tool(params).await?)
}

fn text(res: &rmcp::model::CallToolResult) -> String {
    res.content
        .iter()
        .find_map(|c| c.as_text().map(|t| t.text.clone()))
        .unwrap_or_default()
}

#[tokio::test]
async fn capture_without_window_lists() -> anyhow::Result<()> {
    let audit = Arc::new(MemoryAudit::default());
    let (client, server) = connect(audit.clone()).await?;

    // the mode does not matter without a window
    let res = call_capture(&client, json!({ "mode": "frame" })).await?;
    assert_ne!(res.is_error, Some(true), "{}", text(&res));
    let windows: Vec<WindowInfo> = serde_json::from_str(&text(&res))?;
    for (i, w) in windows.iter().enumerate() {
        assert_eq!(w.z, i as u32);
    }

    let entries = audit.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, "capture list");
    assert_eq!(entries[0].outcome, Outcome::Done);

    client.cancel().await?;
    server.await??;
    Ok(())
}

#[tokio::test]
async fn capture_unknown_window_is_refused() -> anyhow::Result<()> {
    let audit = Arc::new(MemoryAudit::default());
    let (client, server) = connect(audit.clone()).await?;

    let res = call_capture(&client, json!({ "mode": "frame", "window": "0x1" })).await?;
    assert_eq!(res.is_error, Some(true));
    assert!(
        text(&res).contains("no capturable window"),
        "{}",
        text(&res)
    );

    let entries = audit.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, "capture frame 0x1");
    assert!(matches!(entries[0].outcome, Outcome::Failed(_)));

    client.cancel().await?;
    server.await??;
    Ok(())
}

#[tokio::test]
async fn capture_bad_id_is_refused() -> anyhow::Result<()> {
    let (client, server) = connect(Arc::default()).await?;

    let res = call_capture(&client, json!({ "window": "nope" })).await?;
    assert_eq!(res.is_error, Some(true));
    assert!(text(&res).contains("not a window id"), "{}", text(&res));

    client.cancel().await?;
    server.await??;
    Ok(())
}

/// Allows everything, and counts how often it was asked.
#[derive(Default)]
struct Counting(AtomicUsize);

impl Approver for Counting {
    fn ask(&self, _req: ApprovalRequest) -> oneshot::Receiver<Decision> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Decision::Allow);
        rx
    }
}

async fn call_act(
    client: &RunningService<RoleClient, Client>,
    args: serde_json::Value,
) -> anyhow::Result<rmcp::model::CallToolResult> {
    let mut params = CallToolRequestParams::new("act");
    params.arguments = args.as_object().cloned();
    Ok(client.call_tool(params).await?)
}

#[tokio::test]
async fn lists_act_with_its_actions() -> anyhow::Result<()> {
    let (client, server) = connect(Arc::default()).await?;
    let tools = client.list_all_tools().await?;
    let act = tools.iter().find(|t| t.name == "act").expect("no act tool");
    let schema = serde_json::to_string(&act.input_schema)?;
    for action in [
        "invoke",
        "set_value",
        "toggle",
        "select",
        "expand",
        "collapse",
        "scroll_into_view",
    ] {
        assert!(
            schema.contains(&format!("\"{action}\"")),
            "{action} missing from {schema}"
        );
    }
    assert!(!schema.contains("null"), "value is nullable: {schema}");

    client.cancel().await?;
    server.await??;
    Ok(())
}

#[tokio::test]
async fn act_on_a_missing_window_never_asks() -> anyhow::Result<()> {
    let audit = Arc::new(MemoryAudit::default());
    let broker = Arc::new(Broker::new(audit.clone()));
    let approver = Arc::new(Counting::default());
    broker.set_approver(approver.clone());
    let (client, server) = connect_to(broker).await?;

    for window in ["nope", "0x1"] {
        let res = call_act(
            &client,
            json!({ "window": window, "element": "e1", "action": "invoke" }),
        )
        .await?;
        assert_eq!(res.is_error, Some(true), "{window}");
    }
    assert_eq!(approver.0.load(Ordering::SeqCst), 0);

    let entries = audit.entries();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].action, "act invoke e1 on 0x1");
    assert!(matches!(entries[1].outcome, Outcome::Failed(_)));

    client.cancel().await?;
    server.await??;
    Ok(())
}

#[tokio::test]
async fn set_value_needs_a_value() -> anyhow::Result<()> {
    let (client, server) = connect(Arc::default()).await?;
    let res = call_act(
        &client,
        json!({ "window": "0x1", "element": "e1", "action": "set_value" }),
    )
    .await?;
    assert_eq!(res.is_error, Some(true));
    assert!(text(&res).contains("needs a value"), "{}", text(&res));

    client.cancel().await?;
    server.await??;
    Ok(())
}
