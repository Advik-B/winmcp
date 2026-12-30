//! The MCP surface as a real client sees it: winmcp.exe driven by the MCP
//! Inspector CLI. None of these touch the desktop.

mod support;

use support::{SERVER_SAID_NO, inspector};

#[test]
fn initialize_reports_winmcp() {
    let run = inspector(&["--method", "initialize"]);
    assert_eq!(run.code, 0, "{}", run.context());

    let res = &run.out["result"];
    assert_eq!(res["serverInfo"]["name"], "winmcp", "{}", run.context());
    assert_eq!(res["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(
        res["capabilities"]["tools"].is_object(),
        "{}",
        run.context()
    );
    let instructions = res["instructions"].as_str().unwrap_or_default();
    assert!(instructions.contains("capture"), "{}", run.context());
}

#[test]
fn tools_list_is_portable() {
    let run = inspector(&["--method", "tools/list", "--strict"]);
    assert_eq!(run.code, 0, "{}", run.context());
    assert!(
        run.out.get("schemaFindings").is_none(),
        "schema findings: {}",
        run.out["schemaFindings"]
    );

    let tools = run.out["result"]["tools"]
        .as_array()
        .expect("no tools array");
    let capture = tools
        .iter()
        .find(|t| t["name"] == "capture")
        .unwrap_or_else(|| panic!("no capture tool: {}", run.context()));
    let schema = capture["inputSchema"].to_string();
    for mode in ["frame", "elements", "annotated"] {
        assert!(
            schema.contains(&format!("\"{mode}\"")),
            "{mode} missing: {schema}"
        );
    }
    for source in ["uia", "com", "vision"] {
        assert!(
            schema.contains(&format!("\"{source}\"")),
            "source {source} missing: {schema}"
        );
    }
    for name in ["act", "desktop", "arrange"] {
        assert!(
            tools.iter().any(|t| t["name"] == name),
            "no {name} tool: {}",
            run.context()
        );
    }
}

#[test]
fn act_on_a_missing_window_is_refused() {
    // resolve fails before the gate, so no prompt opens
    let run = inspector(&[
        "--method",
        "tools/call",
        "--tool-name",
        "act",
        "--tool-arg",
        "window=0x1",
        "--tool-arg",
        "element=e1",
        "--tool-arg",
        "action=invoke",
    ]);
    assert_eq!(run.code, SERVER_SAID_NO, "{}", run.context());
    assert_eq!(run.error_code().as_deref(), Some("tool_is_error"));
    let text = run.out["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("no capturable window"), "{}", run.context());
}

#[test]
fn capture_without_window_lists() {
    let run = inspector(&["--method", "tools/call", "--tool-name", "capture"]);
    assert_eq!(run.code, 0, "{}", run.context());
    let text = run.out["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    let windows: serde_json::Value =
        serde_json::from_str(text).unwrap_or_else(|e| panic!("not JSON ({e}): {}", run.context()));
    let windows = windows.as_array().expect("not a list");
    for w in windows {
        let id = w["id"].as_str().unwrap_or_default();
        assert!(id.starts_with("0x"), "bad id in {w}");
    }
}

#[test]
fn capture_unknown_window_is_refused() {
    let run = inspector(&[
        "--method",
        "tools/call",
        "--tool-name",
        "capture",
        "--tool-arg",
        "window=0x1",
    ]);
    assert_eq!(run.code, SERVER_SAID_NO, "{}", run.context());
    assert_eq!(run.error_code().as_deref(), Some("tool_is_error"));
    let text = run.out["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("no capturable window"), "{}", run.context());
}

#[test]
fn capture_rejects_an_unknown_mode() {
    let run = inspector(&[
        "--method",
        "tools/call",
        "--tool-name",
        "capture",
        "--tool-arg",
        "mode=bogus",
    ]);
    assert_eq!(run.code, SERVER_SAID_NO, "{}", run.context());
    assert_eq!(run.error_code().as_deref(), Some("tool_is_error"));
    let text = run.out["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("bogus"), "{}", run.context());
}

#[test]
fn unknown_tool_is_refused() {
    let run = inspector(&["--method", "tools/call", "--tool-name", "nope"]);
    assert_eq!(run.code, SERVER_SAID_NO, "{}", run.context());
    assert_eq!(run.error_code().as_deref(), Some("tool_not_found"));
}
