//! `slack::call` — generic escape hatch. Call any Slack Web API method by name
//! with arbitrary params, so the worker covers the entire API on day one even
//! before a method has a typed wrapper.

use std::sync::Arc;

use iii_sdk::IIIClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::deps::Deps;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct CallReq {
    /// Slack Web API method name, e.g. `chat.postMessage`, `team.info`.
    pub method: String,
    /// Method params object (defaults to `{}`).
    #[serde(default)]
    pub params: Option<Value>,
    /// Use the configured user token (`xoxp-`) instead of the bot token. With no
    /// `bot_token` configured, the user token is used either way.
    #[serde(default)]
    pub as_user: bool,
    /// The configured Slack workspace to call (a name from `workspaces`, or
    /// `default`). Absent means the default workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    super::register(
        iii,
        deps,
        "slack::call",
        "Call any Slack Web API method by name with arbitrary params (escape hatch).",
        None,
        |d, req: CallReq| async move {
            let params = req.params.unwrap_or_else(|| json!({}));
            let route = crate::clients::slack::Route {
                workspace: req.workspace,
                use_user_token: req.as_user,
            };
            let value = crate::clients::slack::call_routed(&d, &req.method, params, &route).await?;
            Ok(crate::response::SlackResponse::from_value(value))
        },
    );
}
