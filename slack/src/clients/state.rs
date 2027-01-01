//! Thin wrapper over the engine `state::*` functions (durable KV), and over
//! this worker's own namespace there ([`Own`]).

use std::sync::atomic::{AtomicBool, Ordering};

use iii_sdk::CallRequest;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use serde_json::{Value, json};

pub async fn get(iii: &IIIClient, scope: &str, key: &str, timeout_ms: u64) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: "state::get".into(),
        payload: json!({ "scope": scope, "key": key }),
        action: None,
        timeout_ms: Some(timeout_ms),
    })
    .await
}

pub async fn set(
    iii: &IIIClient,
    scope: &str,
    key: &str,
    value: Value,
    timeout_ms: u64,
) -> Result<(), Error> {
    iii.call(CallRequest {
        function_id: "state::set".into(),
        payload: json!({ "scope": scope, "key": key, "value": value }),
        action: None,
        timeout_ms: Some(timeout_ms),
    })
    .await?;
    Ok(())
}

pub async fn delete(iii: &IIIClient, scope: &str, key: &str, timeout_ms: u64) -> Result<(), Error> {
    iii.call(CallRequest {
        function_id: "state::delete".into(),
        payload: json!({ "scope": scope, "key": key }),
        action: None,
        timeout_ms: Some(timeout_ms),
    })
    .await?;
    Ok(())
}

pub async fn get_string(
    iii: &IIIClient,
    scope: &str,
    key: &str,
    timeout_ms: u64,
) -> Option<String> {
    match get(iii, scope, key, timeout_ms).await {
        Ok(v) => v.as_str().map(str::to_string),
        Err(_) => None,
    }
}

pub async fn get_value(iii: &IIIClient, scope: &str, key: &str, timeout_ms: u64) -> Option<Value> {
    match get(iii, scope, key, timeout_ms).await {
        Ok(v) if !v.is_null() => Some(v),
        _ => None,
    }
}

/// The namespace is named after this worker: `state` gives it to no other.
const PREFIX: &str = "slack";
/// The watches of `slack::message::*`, by their `watch_id`.
const WATCHES: &str = "slack_message_watches";
/// Writes one `put` makes before it gives up, while somebody else keeps
/// changing the record.
const ATTEMPTS: usize = 3;

/// The scope `state::claim-namespace` reserves for this worker. `state` serves
/// it through `slack::state::list` and `compare-and-set`, where writing `null`
/// removes a key (before 0.24.0 the `null` stays, and counts as nothing).
/// Without the claim nothing is read or written.
#[derive(Default)]
pub struct Own {
    claimed: AtomicBool,
    /// `state` refused the claim, and that was logged.
    refused: AtomicBool,
}

impl Own {
    /// Every record.
    pub async fn list(&self, iii: &IIIClient, timeout_ms: u64) -> Result<Vec<Value>, Error> {
        let scope = json!({ "scope": WATCHES });
        match self
            .ask(iii, "slack::state::list", scope, timeout_ms)
            .await?
        {
            Value::Array(mut records) => {
                records.retain(|record| !record.is_null());
                Ok(records)
            }
            other => Err(Error::Handler(format!(
                "slack::state::list answered {other}"
            ))),
        }
    }

    /// Writes `record` over whatever is there; `null` removes it. The worker
    /// that runs the watch is right.
    pub async fn put(
        &self,
        iii: &IIIClient,
        key: &str,
        record: &Value,
        timeout_ms: u64,
    ) -> Result<(), Error> {
        let mut expected = Value::Null;
        for _ in 0..ATTEMPTS {
            let mut request = json!({ "scope": WATCHES, "key": key, "value": record });
            // Left out, it expects nothing stored.
            if !expected.is_null() {
                request["expected"] = expected;
            }
            let write = "slack::state::compare-and-set";
            let answer = self.ask(iii, write, request, timeout_ms).await?;
            expected = answer.get("current").cloned().unwrap_or_default();
            if answer["swapped"] == true || expected == *record {
                return Ok(());
            }
        }
        Err(Error::Handler(
            "somebody else keeps changing the record".into(),
        ))
    }

    /// Calls one of the namespace's functions, claiming it first when that was
    /// not done yet or `state` started again without the claim.
    async fn ask(
        &self,
        iii: &IIIClient,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, Error> {
        if self.claimed.load(Ordering::Relaxed) {
            match call(iii, function_id, payload.clone(), timeout_ms).await {
                Err(error) if unclaimed(&error) => {}
                answer => return answer,
            }
        }
        self.claimed.store(false, Ordering::Relaxed);
        // Harmless when the scope is this worker's already.
        let claim = json!({ "functions_prefix": PREFIX, "scopes": [WATCHES] });
        let claimed = call(iii, "state::claim-namespace", claim, timeout_ms).await;
        claimed.map_err(|error| {
            if !absent(&error) && !self.refused.swap(true, Ordering::Relaxed) {
                tracing::warn!(%error, "`state` gave this worker no namespace: no Slack watch can start");
            }
            let why = match absent(&error) {
                true => "is not running, or older than 0.21.5".to_string(),
                false => format!("gave this worker no namespace of its own: {error}"),
            };
            Error::Handler(format!(
                "watches are kept in the `state` worker, which {why}"
            ))
        })?;
        self.claimed.store(true, Ordering::Relaxed);
        self.refused.store(false, Ordering::Relaxed);
        call(iii, function_id, payload, timeout_ms).await
    }
}

async fn call(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    })
    .await
}

/// The function is not there.
fn absent(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. } if code == "function_not_found")
}

/// `state` does not know the scope for one of this worker's.
fn unclaimed(error: &Error) -> bool {
    absent(error)
        || matches!(error, Error::Remote { message, .. } if message.contains("INVALID_SCOPE"))
}
