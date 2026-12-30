//! A WinMCP server in the test process, wired like `winmcp serve` but with an
//! approver that allows everything, so tests can act without a prompt.

use std::sync::Arc;

use rmcp::model::{CallToolRequestParams, CallToolResult, ClientConfig};
use rmcp::service::RunningService;
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::Value;
use tokio::sync::oneshot;
use winmcp_broker::{ApprovalRequest, Approver, Broker, Decision, MemoryAudit};
use winmcp_mcp::WinMcp;
use winmcp_shield::ShieldService;

pub struct Client;

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
}

struct AllowAll;

impl Approver for AllowAll {
    fn ask(&self, _req: ApprovalRequest) -> oneshot::Receiver<Decision> {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Decision::Allow);
        rx
    }
}

pub struct InProc {
    pub broker: Arc<Broker>,
    pub shields: Arc<ShieldService>,
    client: RunningService<RoleClient, Client>,
}

impl InProc {
    pub async fn start() -> Self {
        let broker = Arc::new(Broker::new(Arc::new(MemoryAudit::default())));
        broker.set_approver(Arc::new(AllowAll));
        let (on_click, on_gone) = (broker.clone(), broker.clone());
        let shields = ShieldService::start(
            move |_| {
                on_click.pause();
            },
            move |t| on_gone.forget_window(t),
        )
        .expect("no shield thread");
        broker.set_shields(shields.clone());
        winmcp_broker::handoff::start(broker.clone()).expect("no handoff thread");

        let (server_io, client_io) = tokio::io::duplex(1 << 16);
        let server = WinMcp::new(broker.clone());
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        let client = Client.serve(client_io).await.expect("no MCP session");
        Self {
            broker,
            shields,
            client,
        }
    }

    pub async fn call(&self, tool: &str, args: Value) -> Reply {
        call(&self.client, tool, args).await
    }
}

pub struct Reply {
    pub error: bool,
    pub texts: Vec<String>,
}

impl Reply {
    /// The first text block as JSON.
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.texts[0])
            .unwrap_or_else(|e| panic!("not JSON ({e}): {:?}", self.texts))
    }

    pub fn text(&self) -> String {
        self.texts.join("\n")
    }
}

pub async fn call(client: &RunningService<RoleClient, Client>, tool: &str, args: Value) -> Reply {
    let mut params = CallToolRequestParams::new(tool.to_owned());
    params.arguments = args.as_object().cloned();
    let res: CallToolResult = client
        .call_tool(params)
        .await
        .unwrap_or_else(|e| panic!("{tool} call failed: {e}"));
    Reply {
        error: res.is_error == Some(true),
        texts: res
            .content
            .iter()
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .collect(),
    }
}

/// The id of the first element with this role, and this name if given.
pub fn element(map: &Value, role: &str, name: Option<&str>) -> String {
    map["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["role"] == role && name.is_none_or(|n| e["name"] == n))
        .unwrap_or_else(|| panic!("no {role} {name:?} in {map}"))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}
