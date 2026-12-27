//! Integration with the `configuration` worker: register a JSON Schema + seed
//! at boot, read the authoritative (env-expanded) value, and observe
//! `configuration::on-updated` so each `configuration:updated` event of this
//! entry re-fetches and applies the change. Timeouts and the screencast rate hot-reload; `default_endpoint`
//! and `os` apply to sessions started after the change.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};

use crate::config::{SharedConfig, WorkerConfig};
use crate::journal::Journal;

pub const CONFIG_ID: &str = "computer";

/// Process-stable entry identity; the form family remains CONFIG_ID.
pub fn config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| CONFIG_ID.to_string())
    })
    .as_str()
}
const CONFIG_FN_ID: &str = "computer::on-config-change";
/// The configuration worker's event source.
const ON_UPDATED_FN: &str = "configuration::on-updated";
const CONFIG_TIMEOUT_MS: u64 = 5_000;
const CONFIG_RETRIES: u32 = 3;

/// Refresh the schema and initialize only an entry with no stored value.
pub async fn register_config(iii: &IIIClient, seed: Option<&WorkerConfig>) -> Result<(), String> {
    let mut payload = json!({
        "id": config_id(),
        "name": "computer",
        "description": "Desktop sessions, capture and sandbox.",
        "schema": WorkerConfig::json_schema(),
        "metadata": { "ui_form": CONFIG_ID },
    });
    // The candidate (seed, else the built-in default) is forwarded
    // unconditionally: `configuration::ensure` installs it atomically ONLY
    // against an absent/null entry, so a stored operator/Compose override is
    // preserved without a client-side read-then-register race.
    payload["initial_value"] = seed.cloned().unwrap_or_default().to_json();
    ensure_configuration(iii, payload).await
}

pub async fn fetch_config(iii: &IIIClient) -> Result<WorkerConfig, String> {
    match try_get_value(iii).await? {
        Some(v) if !v.is_null() => WorkerConfig::from_json(&v),
        _ => {
            tracing::info!("no configuration value found; using built-in defaults");
            Ok(WorkerConfig::default())
        }
    }
}

/// Change some settings of the stored value and leave the rest as written
/// (`${VAR}` templates included). The configuration worker validates the
/// whole and tells every worker that follows this entry.
pub async fn change(
    iii: &IIIClient,
    changes: serde_json::Map<String, Value>,
) -> Result<(), String> {
    let stored = match call_configuration_with_retry(
        iii,
        "configuration::get",
        json!({ "id": config_id(), "raw": true }),
    )
    .await
    {
        Ok(resp) => resp.get("value").cloned().unwrap_or(Value::Null),
        Err(e) if is_not_found(&e) => Value::Null,
        Err(e) => return Err(e),
    };
    let value = changed(stored, changes)?;
    // One attempt: a refused value must surface at once.
    iii.call(
        CallRequest {
            function_id: "configuration::set".to_string(),
            payload: json!({ "id": config_id(), "value": value }),
            action: None,
            timeout_ms: Some(CONFIG_TIMEOUT_MS),
        }
        .namespace("default"),
    )
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// `stored` with `changes`, flat or under a `computer` wrapper as it was.
fn changed(stored: Value, changes: serde_json::Map<String, Value>) -> Result<Value, String> {
    let mut value = if stored.is_null() { json!({}) } else { stored };
    let settings = match value.get("computer") {
        Some(Value::Object(_)) => &mut value["computer"],
        _ => &mut value,
    };
    settings
        .as_object_mut()
        .ok_or("the stored configuration is not an object")?
        .extend(changes);
    Ok(value)
}

/// Initialize atomically when supported, otherwise use the warned legacy path.
async fn ensure_configuration(iii: &IIIClient, payload: serde_json::Value) -> Result<(), String> {
    initialization::ensure_with(payload, |function, payload| {
        call_configuration_with_retry(iii, function, payload)
    })
    .await
}

#[path = "../../crates/config-client/src/initialization.rs"]
mod initialization;

/// Distinguish a missing configuration entry from a service or transport failure.
async fn try_get_value(iii: &IIIClient) -> Result<Option<Value>, String> {
    match call_configuration_with_retry(iii, "configuration::get", json!({ "id": config_id() }))
        .await
    {
        Ok(resp) => Ok(resp.get("value").cloned()),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
struct OnConfigChangeRequest {}

#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
struct OnConfigChangeResponse {
    ok: bool,
}

/// Reload this instance's configuration when its resolved entry is updated:
/// `computer::on-config-change` observes `configuration::on-updated`,
/// filtered on this entry's `configuration:updated` events. The observer
/// stays pending while the configuration worker is absent.
pub fn observe_config_changes(iii: &IIIClient, config: SharedConfig, journal: Arc<Journal>) {
    let cfg = config.clone();
    let engine = iii.clone();
    iii.register_function(
        CONFIG_FN_ID,
        RegisterFunction::new_async(move |_req: OnConfigChangeRequest| {
            let cfg = cfg.clone();
            let (engine, journal) = (engine.clone(), journal.clone());
            async move {
                on_config_change(&engine, &cfg).await;
                journal.apply();
                Ok::<OnConfigChangeResponse, Error>(OnConfigChangeResponse { ok: true })
            }
        })
        .description(
            "Internal: reload computer settings from the authoritative configuration on change.",
        )
        .metadata(json!({ "internal": true })),
    );

    // Lives as long as the connection; dropping the handle keeps it.
    iii.observe(
        Source::function(ON_UPDATED_FN)
            .filters(json!({
                "input.id": { "$eq": config_id() },
                "input.event_type": { "$eq": "configuration:updated" },
            }))
            .capture([Capture::Output]),
        CONFIG_FN_ID,
    );
}

async fn on_config_change(iii: &IIIClient, config: &SharedConfig) {
    match fetch_config(iii).await {
        Ok(cfg) => {
            config.store(std::sync::Arc::new(cfg));
            tracing::info!("computer configuration reloaded");
        }
        Err(e) => tracing::error!(error = %e, "config-change: keeping previous config"),
    }
}

/// `true` only when the error carries the configuration worker's standalone
/// `NOT_FOUND` entry code, identified by the outermost `remote error (<code>)` envelope code rather than a substring or token scan of the message, so
/// a compound code such as `RESOURCE_NOT_FOUND`/`STATEMENT_NOT_FOUND` or the
/// engine's lowercase missing-FUNCTION code `function_not_found` still
/// propagates as a failure instead of being read as "nothing stored yet".
fn is_not_found(error: &str) -> bool {
    // Anchor on the SDK's own rendering instead of scanning the whole string:
    // a remote failure prints as `remote error ({code}): {message}`, and this
    // worker wraps a retried get as
    // `configuration::get failed after CONFIG_RETRIES attempts: {err}`. Peel
    // exactly that one wrapper (never a foreign one or a different attempt
    // count) and then require the NOT_FOUND envelope at the very start, so a
    // NOT_FOUND code buried in an unrelated message, a nested envelope, or a
    // different wrapper stays a real failure and propagates.
    const RETRY_WRAPPER: &str = "configuration::get failed after 3 attempts: ";
    const _: () = assert!(CONFIG_RETRIES == 3);
    let raw = error.trim();
    let raw = raw.strip_prefix(RETRY_WRAPPER).unwrap_or(raw);
    raw == "NOT_FOUND"
        || raw == "remote error (NOT_FOUND):"
        || raw.starts_with("remote error (NOT_FOUND): ")
}

async fn call_configuration_with_retry(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, String> {
    let mut last_err = String::new();
    for attempt in 1..=CONFIG_RETRIES {
        match iii
            .call(
                CallRequest {
                    function_id: function_id.to_string(),
                    payload: payload.clone(),
                    action: None,
                    timeout_ms: Some(CONFIG_TIMEOUT_MS),
                }
                .namespace("default"),
            )
            .await
        {
            Ok(v) => return Ok(v),
            Err(e) => {
                last_err = e.to_string();
                if matches!(&e, iii_sdk::errors::Error::Remote { code, .. } if code == "function_not_found" || code == "NOT_FOUND")
                {
                    return Err(last_err);
                }
                if attempt < CONFIG_RETRIES {
                    tracing::warn!(
                        function_id,
                        attempt,
                        error = %last_err,
                        "configuration RPC failed; retrying"
                    );
                    tokio::time::sleep(Duration::from_millis(250 * u64::from(attempt))).await;
                }
            }
        }
    }
    Err(format!(
        "{function_id} failed after {CONFIG_RETRIES} attempts: {last_err}"
    ))
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/config-client/tests/support/is_not_found_cases.rs"
    ));

    /// The missing-entry classifier only seeds on the configuration worker's
    /// standalone `NOT_FOUND` envelope; every unrelated failure or compound
    /// code propagates instead of clobbering a stored value with a default.
    #[test]
    fn is_not_found_matches_only_the_envelope_code() {
        assert_missing_entry_contract(super::is_not_found);
    }
}
