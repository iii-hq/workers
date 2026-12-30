//! `widgets::on-change`: that a widget was written again, or removed. It says
//! which, and nothing of what is in it: the app opens it again.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::functions::{About, Spec};
use crate::worker::Worker;

pub const ON_CHANGE: &str = "widgets::on-change";

const ABOUT: About = About {
    id: ON_CHANGE,
    title: "A widget changed",
    says: "One call each time a widget is written or removed. Observe it and filter on input.widget_id or \
input.session_id, then open the widget again. Private: only the widgets worker calls it.",
    agents: false,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    pub widget_id: String,
    pub session_id: String,
    /// The one it is at now, or was at when it was removed.
    pub version: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

pub fn specs() -> [Spec; 1] {
    [Spec::new::<Changed, Changed>(ABOUT)]
}

/// Registers it, and tells of everything that changes from now on.
pub fn register(iii: &Arc<IIIClient>, worker: &Arc<Worker>) {
    let [spec] = specs();
    let function = iii.register_function(
        ON_CHANGE,
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
            .description(ABOUT.says)
            .metadata(json!({ "title": ABOUT.title }))
            .request_format(json!(spec.request_schema))
            .response_format(json!(spec.response_schema))
            .private(),
    );
    let (iii, mut changes) = (iii.clone(), worker.changes());
    tokio::spawn(async move {
        loop {
            let changed = match changes.recv().await {
                Ok(changed) => changed,
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "changes of widgets weren't told");
                    continue;
                }
                Err(RecvError::Closed) => return,
            };
            if !function.is_observed() {
                continue;
            }
            let call = CallRequest {
                action: Some(CallAction::Void),
                ..CallRequest::new(ON_CHANGE, json!(changed))
            };
            if let Err(error) = iii.call(call).await {
                tracing::warn!(%error, "a change of a widget wasn't told");
            }
        }
    });
}
