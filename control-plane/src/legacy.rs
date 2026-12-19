//! One-time cleanup of the old TypeScript worker's state (ARCHITECTURE §7b):
//! the `summary:*` and `controller:*` keys of the `state` worker's scope
//! `control-plane`. Best effort: a missing `state` worker or any error is
//! logged and the worker starts anyway.

use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::store::Store;

const SCOPE: &str = "control-plane";
const DONE_SETTING: &str = "legacy_state_cleaned";
const TIMEOUT_MS: u64 = 5_000;

fn legacy_key(key: &str) -> bool {
    key.starts_with("summary:") || key.starts_with("controller:")
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, iii_sdk::Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(TIMEOUT_MS),
    })
    .await
}

/// Deletes the old keys once; afterwards the setting `legacy_state_cleaned`
/// stops it from asking again.
pub async fn cleanup(iii: &IIIClient, store: &Store) {
    if store.setting(DONE_SETTING).ok().flatten().is_some() {
        return;
    }
    let listed = tokio::time::timeout(
        Duration::from_millis(TIMEOUT_MS),
        call(iii, "state::list_keys", json!({ "scope": SCOPE })),
    )
    .await;
    let keys: Vec<String> = match listed {
        Ok(Ok(answer)) => answer["keys"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|key| key.as_str().map(str::to_owned))
            .filter(|key| legacy_key(key))
            .collect(),
        Ok(Err(error)) => {
            tracing::info!(%error, "old control-plane state not cleaned (no state worker?); will try again at the next start");
            return;
        }
        Err(_) => {
            tracing::info!(
                "old control-plane state not cleaned (state worker too slow); will try again at the next start"
            );
            return;
        }
    };
    let mut failed = 0usize;
    for key in &keys {
        if call(iii, "state::delete", json!({ "scope": SCOPE, "key": key }))
            .await
            .is_err()
        {
            failed += 1;
        }
    }
    tracing::info!(
        found = keys.len(),
        failed,
        "removed the old control-plane state keys"
    );
    if failed == 0 {
        let _ = store.set_setting(DONE_SETTING, "1");
    }
}

#[cfg(test)]
mod tests {
    use super::legacy_key;

    #[test]
    fn only_the_old_workers_keys_are_legacy() {
        assert!(legacy_key("summary:all"));
        assert!(legacy_key("controller:prj_1"));
        assert!(!legacy_key("anything-else"));
    }
}
