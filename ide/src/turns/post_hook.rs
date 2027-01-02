//! An IDE installed before its harness keeps recording changes during the upgrade.
use super::POST_HOOK_FN_ID;
use iii_sdk::{IIIClient, ObserverHandle, ObserverState, Source};
use serde_json::json;
use std::time::Duration;

const LIVE: &str = "iii::background::running";

async fn supports_live(iii: &IIIClient) -> bool {
    let Ok(reply) = iii
        .call(iii_sdk::CallRequest {
            function_id: "engine::functions::list".into(),
            payload: json!({"prefix": LIVE, "include_internal": true}),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
    else {
        return false;
    };
    reply["functions"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| row["function_id"] == LIVE))
}

/// Waits until a harness refuses the arguments: also an older one that is put
/// back after a newer one had taken them. False once the observer is gone.
async fn rejected(handle: &ObserverHandle) -> bool {
    let changed = std::sync::Arc::new(tokio::sync::Notify::new());
    let wake = changed.clone();
    let listener = handle.on_state_change(move |_, _| wake.notify_one());
    let refused = loop {
        match handle.state() {
            ObserverState::Disposed => break false,
            ObserverState::Error | ObserverState::Suspended
                if handle.reason().is_some_and(|reason| {
                    matches!(reason.code.as_str(), "INVALID_ARGS" | "CONFIG_ERROR")
                }) =>
            {
                break true;
            }
            _ => changed.notified().await,
        }
    };
    listener.unsubscribe();
    refused
}

pub(super) fn register(iii: &IIIClient, current: Source, legacy: Source) {
    let mut hook = iii.observe(current.clone(), POST_HOOK_FN_ID);
    let iii = iii.clone();
    tokio::spawn(async move {
        while rejected(&hook).await {
            // dispose queues unobserve on its first poll. Send the replacement
            // next on the same connection, without waiting for the round trip.
            let (_, old) = tokio::join!(biased; hook.dispose(), async {
                iii.observe(legacy.clone(), POST_HOOK_FN_ID)
            });
            loop {
                tokio::time::sleep(Duration::from_secs(10)).await;
                if supports_live(&iii).await {
                    break;
                }
            }
            let (_, replacement) = tokio::join!(biased; old.dispose(), async {
                iii.observe(current.clone(), POST_HOOK_FN_ID)
            });
            hook = replacement;
        }
    });
}
