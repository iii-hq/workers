//! An observable function that says "something changed, read again" to every
//! browser: `ade::workspace::on-changed`, `ade::themes::on-changed` and
//! `ade::chat-rows::on-changed`.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, Observer, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::watch;

use crate::for_observer;

const RING_GAP: Duration = Duration::from_millis(100);

/// The event a doorbell is called with: empty. Read again what it rings for.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ChangedEvent {}

/// Register `function_id` and ring it after each change of `changed`:
/// browsers do not poll, they read again on the ring. The writer's own tab is
/// rung too: an injected page (learn-iii) calling over the bus is the tab that
/// has to show the result.
pub fn register(
    iii: &Arc<IIIClient>,
    function_id: &'static str,
    description: &'static str,
    mut changed: watch::Receiver<()>,
) {
    // Every observer is rung once as soon as it is active: a browser's first
    // read raced its observe, and an observer announced again after its
    // browser reattached missed whatever was written while it was away. The
    // ring is a call of the function for that observer alone, delivered like
    // every ring.
    let ring_iii = iii.clone();
    iii.on_observer_added_for(function_id, move |obs: Observer| {
        let iii = ring_iii.clone();
        async move {
            tokio::spawn(async move {
                if obs.accepted().await.is_err() {
                    return;
                }
                let request = for_observer::void_call(function_id, json!({}), obs.id());
                if let Err(error) = iii.call(request).await {
                    tracing::debug!(function_id, observer_id = obs.id(), %error, "ring failed");
                }
            });
            Ok(())
        }
    });
    iii.on_observation_match_for(function_id, for_observer::every_call());
    iii.register_function(
        function_id,
        RegisterFunction::new(|event: ChangedEvent| Ok::<_, Error>(event))
            .description(description)
            .private(),
    );
    let iii = iii.clone();
    tokio::spawn(async move {
        while changed.changed().await.is_ok() {
            if iii.is_observed(function_id) {
                ring(&iii, function_id).await;
            }
            // ponytail: a fixed gap bounds a burst (the divider writes on every
            // keydown) to ~10 rings/s; the watch channel still rings once more
            // after the burst ends.
            tokio::time::sleep(RING_GAP).await;
        }
    });
}

async fn ring(iii: &IIIClient, function_id: &str) {
    let request = CallRequest {
        function_id: function_id.to_string(),
        payload: json!({}),
        action: Some(CallAction::Void),
        timeout_ms: None,
    };
    if let Err(error) = iii.call(request).await {
        tracing::debug!(function_id, %error, "ring failed");
    }
}
