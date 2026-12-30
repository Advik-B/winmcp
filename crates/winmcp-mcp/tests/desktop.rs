//! The `desktop` and `arrange` tools over MCP. Nothing here changes the
//! desktop: `desktop` only reads it, and every `arrange` call is refused or
//! fails its checks before it acts.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rmcp::model::{CallToolRequestParams, CallToolResult, ClientConfig};
use rmcp::service::RunningService;
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use winmcp_broker::{ApprovalRequest, Approver, Broker, Decision, MemoryAudit, Subject};
use winmcp_core::{Outcome, SettingKind};
use winmcp_mcp::WinMcp;
use winmcp_world::history::History;

struct Client;

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
}

/// Denies every prompt, and keeps what it was asked.
#[derive(Default)]
struct Counting(AtomicUsize, std::sync::Mutex<Vec<ApprovalRequest>>);

impl Approver for Counting {
    fn ask(&self, req: ApprovalRequest) -> oneshot::Receiver<Decision> {
        self.0.fetch_add(1, Ordering::SeqCst);
        self.1.lock().unwrap().push(req);
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Decision::Deny);
        rx
    }
}

struct Session {
    client: RunningService<RoleClient, Client>,
    server: tokio::task::JoinHandle<anyhow::Result<()>>,
    audit: Arc<MemoryAudit>,
    approver: Arc<Counting>,
    dir: PathBuf,
}

impl Session {
    async fn start() -> anyhow::Result<Self> {
        let audit = Arc::new(MemoryAudit::default());
        let broker = Arc::new(Broker::new(audit.clone()));
        let approver = Arc::new(Counting::default());
        broker.set_approver(approver.clone());
        let dir = std::env::temp_dir().join(format!(
            "winmcp-mcp-desktop-{}-{}",
            std::process::id(),
            nanos()
        ));
        std::fs::create_dir_all(&dir)?;

        let (server_io, client_io) = tokio::io::duplex(1 << 16);
        let server = WinMcp::with_history(broker, History::at(dir.join("history")));
        let server = tokio::spawn(async move {
            server.serve(server_io).await?.waiting().await?;
            anyhow::Ok(())
        });
        let client = Client.serve(client_io).await?;
        Ok(Self {
            client,
            server,
            audit,
            approver,
            dir,
        })
    }

    async fn call(&self, tool: &str, args: Value) -> anyhow::Result<CallToolResult> {
        let mut params = CallToolRequestParams::new(tool.to_owned());
        params.arguments = args.as_object().cloned();
        Ok(self.client.call_tool(params).await?)
    }

    fn asked(&self) -> usize {
        self.approver.0.load(Ordering::SeqCst)
    }

    async fn end(self) -> anyhow::Result<()> {
        self.client.cancel().await?;
        self.server.await??;
        let _ = std::fs::remove_dir_all(&self.dir);
        Ok(())
    }
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

fn text(res: &CallToolResult) -> String {
    res.content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn lists_desktop_and_arrange() -> anyhow::Result<()> {
    let s = Session::start().await?;
    let tools = s.client.list_all_tools().await?;
    for name in ["desktop", "arrange"] {
        let tool = tools
            .iter()
            .find(|t| t.name == name)
            .unwrap_or_else(|| panic!("no {name} tool"));
        let schema = serde_json::to_string(&tool.input_schema)?;
        assert!(
            !schema.contains("null"),
            "{name} has a nullable field: {schema}"
        );
    }
    let arrange = tools.iter().find(|t| t.name == "arrange").unwrap();
    let schema = serde_json::to_string(&arrange.input_schema)?;
    for word in [
        "move_icons",
        "set_wallpaper",
        "set_theme",
        "undo",
        "fill",
        "span",
        "wallpaper",
    ] {
        assert!(
            schema.contains(&format!("\"{word}\"")),
            "{word} missing: {schema}"
        );
    }
    let description = arrange.description.as_deref().unwrap_or_default();
    assert!(description.contains("column 2, row 3 is the pixel (150, 300)"));
    s.end().await
}

#[tokio::test]
async fn desktop_reads_the_scene() -> anyhow::Result<()> {
    let s = Session::start().await?;
    let res = s.call("desktop", json!({})).await?;
    assert_ne!(res.is_error, Some(true), "{}", text(&res));
    let scene: Value = serde_json::from_str(
        res.content[0]
            .as_text()
            .map(|t| t.text.as_str())
            .unwrap_or(""),
    )?;
    assert!(!scene["monitors"].as_array().unwrap().is_empty());
    assert_eq!(scene["changes"], json!([]));
    assert_eq!(s.audit.entries()[0].action, "desktop");
    s.end().await
}

#[tokio::test]
async fn bad_arrange_calls_never_ask() -> anyhow::Result<()> {
    let s = Session::start().await?;
    let calls = [
        json!({ "action": "move_icons" }),
        json!({ "action": "move_icons", "moves": [{ "icon": "i99999", "x": 0, "y": 0 }] }),
        json!({ "action": "move_icons", "moves": [{ "icon": "i1", "x": 0 }] }),
        json!({ "action": "move_icons",
                "moves": [{ "icon": "i1", "x": 0, "y": 0, "monitor": 0, "column": 0, "row": 0 }] }),
        json!({ "action": "set_wallpaper" }),
        json!({ "action": "set_wallpaper",
                "wallpapers": [{ "monitor": 0, "path": "C:\\no\\such\\winmcp.png" }] }),
        json!({ "action": "set_wallpaper", "wallpapers": [{ "monitor": 99, "path": "x.png" }] }),
        json!({ "action": "set_wallpaper", "background": "blue" }),
        json!({ "action": "set_theme" }),
        json!({ "action": "set_theme", "accent": "blue" }),
        json!({ "action": "undo" }),
        json!({ "action": "undo", "change": "u7" }),
    ];
    for args in &calls {
        let res = s.call("arrange", args.clone()).await?;
        assert_eq!(res.is_error, Some(true), "{args}: {}", text(&res));
    }
    assert_eq!(s.asked(), 0);
    let res = s.call("arrange", json!({ "action": "undo" })).await?;
    assert!(text(&res).contains("nothing to undo"), "{}", text(&res));
    s.end().await
}

#[tokio::test]
async fn a_denied_theme_is_refused_and_changes_nothing() -> anyhow::Result<()> {
    let s = Session::start().await?;
    let before = s.call("desktop", json!({})).await?;
    let res = s
        .call(
            "arrange",
            json!({ "action": "set_theme", "apps": "light", "system": "dark",
                    "accent": "#c42b1c", "accent_on_title_bars": true }),
        )
        .await?;
    assert_eq!(res.is_error, Some(true));
    assert!(text(&res).contains("did not allow"), "{}", text(&res));
    let req = s.approver.1.lock().unwrap()[0].clone();
    assert_eq!(req.subject, Subject::Setting(SettingKind::Theme));
    assert_eq!(
        req.action,
        "Set apps to light mode, Windows to dark mode, the accent colour to #c42b1c, the \
         accent on title bars."
    );
    let after = s.call("desktop", json!({})).await?;
    let theme = |r: &CallToolResult| -> Value {
        serde_json::from_str::<Value>(r.content[0].as_text().unwrap().text.as_str()).unwrap()
            ["theme"]
            .clone()
    };
    assert_eq!(theme(&before), theme(&after));
    s.end().await
}

#[tokio::test]
async fn a_denied_wallpaper_is_refused_and_audited() -> anyhow::Result<()> {
    let s = Session::start().await?;
    // the image is only checked, never shown: the person says no
    let image = s.dir.join("wall.png");
    std::fs::write(&image, b"not really a png")?;
    let res = s
        .call(
            "arrange",
            json!({ "action": "set_wallpaper",
                    "wallpapers": [{ "monitor": 0, "path": image }] }),
        )
        .await?;
    assert_eq!(res.is_error, Some(true));
    assert!(text(&res).contains("did not allow"), "{}", text(&res));
    assert_eq!(s.asked(), 1);

    let req = s.approver.1.lock().unwrap()[0].clone();
    assert_eq!(req.subject, Subject::Setting(SettingKind::Wallpaper));
    assert!(req.lasting);
    assert!(req.action.contains("monitor 0"), "{}", req.action);

    let entries = s.audit.entries();
    let last = entries.last().unwrap();
    assert!(
        last.action.starts_with("arrange: Set monitor 0"),
        "{}",
        last.action
    );
    assert!(matches!(last.outcome, Outcome::Refused(_)));
    s.end().await
}
