//! What this worker tells pages by itself: `devices::on-changed` is private and
//! returns the event it is called with, which is what observers get.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const ON_CHANGED_FN: &str = "devices::on-changed";

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChangedEvent {
    /// The device or the wish that changed, or a pool. Read `devices::list` for
    /// how things are.
    pub id: String,
}

pub fn register(iii: &IIIClient) {
    iii.register_function(
        ON_CHANGED_FN,
        RegisterFunction::new(|event: ChangedEvent| Ok::<_, Error>(event))
            .description(
                "A device was asked for, is on its way, is there, or is gone, whoever did it. \
                 No args; read devices::list again.",
            )
            .private(),
    );
}

/// Tell everybody who observes it. Doesn't wait, and works from any thread.
pub fn teller(iii: Arc<IIIClient>) -> Box<dyn Fn(&str) + Send + Sync> {
    Box::new(move |id| {
        if !iii.is_observed(ON_CHANGED_FN) {
            return;
        }
        let request = CallRequest {
            function_id: ON_CHANGED_FN.to_string(),
            payload: json!({ "id": id }),
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        let iii = iii.clone();
        tokio::spawn(async move {
            if let Err(error) = iii.call(request).await {
                tracing::warn!(%error, "could not tell that a device changed");
            }
        });
    })
}
