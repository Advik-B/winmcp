//! The `act` tool: tier-1 UIA actions on an element of a granted window.

use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use schemars::JsonSchema;
use serde::Deserialize;
use winmcp_broker::Broker;
use winmcp_world::inventory;
use winmcp_world::uia::{self, Action};

use crate::tool::{ToolError, blocking, fail, finish};

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActKind {
    /// Press a button, follow a link, open a menu item.
    Invoke,
    /// Replace the text of a field with `value`.
    SetValue,
    /// Flip a check box or toggle button.
    Toggle,
    /// Select a list item, tab or radio button.
    Select,
    Expand,
    Collapse,
    ScrollIntoView,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ActArgs {
    /// The window id from the window list, such as `0x1a2b`.
    pub window: String,
    /// The element id from the last element map of that window, such as `e7`.
    pub element: String,
    pub action: ActKind,
    /// The text for `set_value`. Leave it out for the other actions.
    // a plain string in the schema, like capture's window
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub value: Option<String>,
}

pub async fn act(broker: &Broker, args: ActArgs) -> Result<CallToolResult, ErrorData> {
    let ActArgs {
        window,
        element,
        action,
        value,
    } = args;
    let action = match (action, value) {
        (ActKind::SetValue, Some(v)) => Action::SetValue(v),
        (ActKind::SetValue, None) => {
            return fail(
                broker,
                None,
                format!("act set_value {element} on {window}"),
                ToolError::BadArgs("set_value needs a value".into()),
            );
        }
        (ActKind::Invoke, _) => Action::Invoke,
        (ActKind::Toggle, _) => Action::Toggle,
        (ActKind::Select, _) => Action::Select,
        (ActKind::Expand, _) => Action::Expand,
        (ActKind::Collapse, _) => Action::Collapse,
        (ActKind::ScrollIntoView, _) => Action::ScrollIntoView,
    };
    let what = format!("act {} {element} on {window}", action.name());

    // resolve first: a window that is not there never opens a prompt
    let id = window.clone();
    let resolved = blocking(move || {
        let (hwnd, info) = inventory::resolve(&id)?;
        Ok((info, inventory::owner_chain(hwnd)))
    })
    .await;
    let (info, owners) = match resolved {
        Ok(r) => r,
        Err(e) => return fail(broker, None, what, e),
    };

    let ask = format!(
        "Operate this app: click, type and select. The first action is {} on {element}.",
        action.name()
    );
    let cap = match broker.authorize(&info, &owners, &ask).await {
        Ok(cap) => cap,
        Err(e) => return fail(broker, None, what, e),
    };
    if let Some(hwnd) = info.hwnd() {
        broker.cover(hwnd, cap.id);
    }

    let res = blocking(move || Ok(uia::act(&window, &element, &action)?)).await;
    finish(broker, Some(cap.id), what, res, |done| {
        Ok(vec![ContentBlock::text(format!(
            "{done}. Capture again to see the result."
        ))])
    })
}
