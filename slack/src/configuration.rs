//! Integration with the `configuration` worker — the schema the console renders
//! as an editable form, plus hot-reload of all fields without restart.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::ingress;

pub type ConfigCell = Arc<RwLock<Arc<WorkerConfig>>>;

pub const DEFAULT_CONFIG_ID: &str = "slack";

/// The configuration entry this worker owns.
///
/// `III_CONFIG_NAME` when a supervisor set it, else the built-in name. A worker
/// that hardcodes its id turns that id into a global scarce name: two instances
/// share one entry and take turns overwriting it, and each write wakes both.
/// Being told which entry is its own is what lets them differ.
pub fn config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_CONFIG_ID.to_string())
    })
    .as_str()
}
const CONFIG_FN_ID: &str = "slack::on-config-change";
/// The configuration worker's change event.
const ON_UPDATED_FN: &str = "configuration::on-updated";
const CONFIG_RETRIES: u32 = 3;
const CONFIG_RETRY_BACKOFF_MS: u64 = 250;

fn config_rpc_timeout_ms(seed: Option<&WorkerConfig>) -> u64 {
    seed.map(|s| s.timeout_ms)
        .unwrap_or_else(|| WorkerConfig::default().timeout_ms)
}

/// Refresh the Slack schema without replacing settings already stored by the operator.
pub async fn register_config(iii: &IIIClient, seed: Option<&WorkerConfig>) -> Result<(), String> {
    let mut payload = json!({
        "id": config_id(),
        "name": "Slack",
        "description": "Connect Slack workspaces, with a bot or your own user token, and set chat defaults.",
        "schema": WorkerConfig::json_schema(),
        "metadata": { "ui_form": DEFAULT_CONFIG_ID },
    });
    // The candidate (seed, else the built-in default) is forwarded
    // unconditionally: `configuration::ensure` installs it atomically ONLY
    // against an absent/null entry, so a stored operator/Compose override is
    // preserved without a client-side read-then-register race.
    payload["initial_value"] = seed
        .map(|value| value.to_json())
        .unwrap_or_else(|| WorkerConfig::default().to_json());
    initialization::ensure_with(payload, |function, payload| {
        call_configuration_with_retry(iii, function, payload, config_rpc_timeout_ms(seed))
    })
    .await
}

#[path = "../../crates/config-client/src/initialization.rs"]
mod initialization;

pub async fn fetch_config(iii: &IIIClient) -> Result<WorkerConfig, String> {
    fetch_config_with_timeout(iii, WorkerConfig::default().timeout_ms).await
}

async fn fetch_config_with_timeout(
    iii: &IIIClient,
    timeout_ms: u64,
) -> Result<WorkerConfig, String> {
    let cfg = match try_get_config_value(iii, timeout_ms).await? {
        Some(value) if !value.is_null() => WorkerConfig::from_json(&value)?,
        _ => {
            tracing::info!("no slack configuration value found; using built-in default");
            WorkerConfig::default()
        }
    };
    Ok(cfg.expand_process_env().with_env_fallback())
}

/// `true` when the configuration worker failed `${VAR}` expansion against the
/// engine's environment (`EXPAND_FAILED`). In that case the variable may live
/// in this worker's own environment (e.g. Compose `env_file` / `environment`),
/// so we retry with `raw: true` and expand against our process env.
fn is_expand_failed(error: &str) -> bool {
    const RETRY_WRAPPER: &str = "configuration::get failed after 3 attempts: ";
    const _: () = assert!(CONFIG_RETRIES == 3);
    let raw = error.trim();
    let raw = raw.strip_prefix(RETRY_WRAPPER).unwrap_or(raw);
    raw == "EXPAND_FAILED"
        || raw == "remote error (EXPAND_FAILED):"
        || raw.starts_with("remote error (EXPAND_FAILED): ")
}

/// `true` for the one error that is a definitive answer rather than a
/// failure: the configuration worker's uppercase `NOT_FOUND` entry code.
/// Matched case-SENSITIVELY — the engine's missing-function code is the
/// lowercase `function_not_found` and a backend lookup failure is
/// `statement_not_found`; those must propagate as errors instead of being
/// read as "nothing stored yet", which would seed a default over a stored
/// operator/override value.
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

/// Read within the requested deadline; propagate all errors except genuine entry absence.
/// If the engine's configuration worker fails `${VAR}` expansion (`EXPAND_FAILED`),
/// re-read with `raw: true` so the worker can expand templates against its own process env.
async fn try_get_config_value(iii: &IIIClient, timeout_ms: u64) -> Result<Option<Value>, String> {
    match call_configuration_with_retry(
        iii,
        "configuration::get",
        json!({ "id": config_id() }),
        timeout_ms,
    )
    .await
    {
        Ok(resp) => Ok(resp.get("value").cloned()),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) if is_expand_failed(&e) => {
            tracing::debug!(
                error = %e,
                "configuration::get env expansion failed in engine; falling back to raw read with worker env"
            );
            match call_configuration_with_retry(
                iii,
                "configuration::get",
                json!({ "id": config_id(), "raw": true }),
                timeout_ms,
            )
            .await
            {
                Ok(resp) => Ok(resp.get("value").cloned()),
                Err(raw_err) if is_not_found(&raw_err) => Ok(None),
                Err(raw_err) => Err(raw_err),
            }
        }
        Err(e) => Err(e),
    }
}

/// Apply a validated config snapshot. Returns false when rejected.
pub async fn apply_config(cell: &ConfigCell, cfg: WorkerConfig) -> bool {
    if let Err(reason) = cfg.validate() {
        tracing::warn!(reason = %reason, "config reload rejected; keeping previous config");
        return false;
    }
    let rotated = cell.read().await.bot_token != cfg.bot_token;
    if rotated {
        tracing::info!("bot_token rotated (value not logged)");
    }
    *cell.write().await = Arc::new(cfg);
    true
}

/// Register the internal reload handler and observe `configuration::on-updated`
/// for this worker's entry with it. The observer stays `pending` while the
/// configuration worker is absent; dropping the handle does not dispose it.
pub fn observe_config_changes(
    iii: &Arc<IIIClient>,
    cell: ConfigCell,
    deps: Arc<Deps>,
) -> ObserverHandle {
    let cell_for_fn = cell.clone();
    let engine = iii.clone();
    iii.register_function(
        CONFIG_FN_ID,
        RegisterFunction::new_async(move |_payload: ConfigChangeRequest| {
            let cell = cell_for_fn.clone();
            let engine = engine.clone();
            let deps = deps.clone();
            async move {
                on_config_change(&engine, &cell, &deps).await;
                Ok::<_, Error>(ConfigChangeAck { ok: true })
            }
        })
        .description("Internal: reload slack configuration from the authoritative store on change.")
        .metadata(json!({ "internal": true })),
    );

    iii.observe(
        Source::function(ON_UPDATED_FN)
            .filters(config_update_filters(config_id()))
            .capture([Capture::Output]),
        CONFIG_FN_ID,
    )
}

/// Selects the `configuration:updated` events of one entry.
fn config_update_filters(id: &str) -> Value {
    json!({
        "input.id": { "$eq": id },
        "input.event_type": { "$eq": "configuration:updated" },
    })
}

async fn on_config_change(iii: &IIIClient, cell: &ConfigCell, deps: &Arc<Deps>) {
    let timeout_ms = cell.read().await.timeout_ms;
    match fetch_config_with_timeout(iii, timeout_ms).await {
        Ok(cfg) => {
            let before = cell.read().await.clone();
            if apply_config(cell, cfg).await {
                ingress::apply(deps).await;
                tracing::info!("slack configuration reloaded");
                // Where the app posts follows its tokens and its channel.
                let after = cell.read().await.clone();
                if before.default_channel != after.default_channel
                    || before.bot_token != after.bot_token
                    || before.user_token != after.user_token
                {
                    tokio::spawn(crate::channel::announce_until_said(deps.clone(), false));
                }
            }
        }
        Err(e) => {
            tracing::error!(error = %e, "config-change: fetch failed; keeping previous config")
        }
    }
}

async fn call_configuration_with_retry(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, String> {
    let mut last_err = String::new();
    for attempt in 1..=CONFIG_RETRIES {
        match iii
            .call(
                CallRequest {
                    function_id: function_id.to_string(),
                    payload: payload.clone(),
                    action: None,
                    timeout_ms: Some(timeout_ms),
                }
                .namespace("default"),
            )
            .await
        {
            Ok(v) => return Ok(v),
            Err(e) => {
                last_err = e.to_string();
                if matches!(
                    &e,
                    iii_sdk::errors::Error::Remote { code, .. }
                        if code == "function_not_found"
                            || code == "NOT_FOUND"
                            || code == "EXPAND_FAILED"
                ) {
                    return Err(last_err);
                }
                if attempt < CONFIG_RETRIES {
                    tokio::time::sleep(Duration::from_millis(
                        CONFIG_RETRY_BACKOFF_MS * u64::from(attempt),
                    ))
                    .await;
                }
            }
        }
    }
    Err(format!(
        "{function_id} failed after {CONFIG_RETRIES} attempts: {last_err}"
    ))
}

#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct ConfigChangeAck {
    pub ok: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
pub struct ConfigChangeRequest {}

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

    /// Do not seed Slack settings when a failed service merely mentions NOT_FOUND.
    #[test]
    fn missing_entry_detection_does_not_mask_service_failures() {
        assert!(super::is_not_found("NOT_FOUND"));
        assert!(super::is_not_found(
            "remote error (NOT_FOUND): configuration not found"
        ));
        assert!(super::is_not_found(
            "configuration::get failed after 3 attempts: remote error (NOT_FOUND): missing"
        ));
        assert!(!super::is_not_found("function_not_found"));
        assert!(!super::is_not_found("statement_not_found"));
        assert!(!super::is_not_found("RESOURCE_NOT_FOUND"));
        assert!(!super::is_not_found(
            "remote error (ADAPTER_ERROR): NOT_FOUND"
        ));
        assert!(!super::is_not_found(
            "remote error (OTHER): remote error (NOT_FOUND): nested"
        ));
        assert!(!super::is_not_found(
            "configuration::get failed after 3 attempts: function_not_found"
        ));
    }

    use super::*;

    #[test]
    fn config_observer_selects_updates_of_this_entry() {
        assert_eq!(
            config_update_filters("slack"),
            json!({
                "input.id": { "$eq": "slack" },
                "input.event_type": { "$eq": "configuration:updated" },
            })
        );
    }

    #[tokio::test]
    async fn apply_config_swaps_fields() {
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
        let next = WorkerConfig {
            bot_token: "xoxb-new".into(),
            timeout_ms: 500,
            ..WorkerConfig::default()
        };
        assert!(apply_config(&cell, next).await);
        let snap = cell.read().await.clone();
        assert_eq!(snap.bot_token, "xoxb-new");
        assert_eq!(snap.timeout_ms, 500);
    }

    #[test]
    fn expand_failed_matches_only_the_envelope_code() {
        assert!(super::is_expand_failed("EXPAND_FAILED"));
        assert!(super::is_expand_failed(
            "remote error (EXPAND_FAILED): configuration 'default-slack' references unset environment variable(s): SLACK_BOT_TOKEN"
        ));
        assert!(super::is_expand_failed(
            "configuration::get failed after 3 attempts: remote error (EXPAND_FAILED): unset SLACK_BOT_TOKEN"
        ));
        assert!(!super::is_expand_failed("NOT_FOUND"));
        assert!(!super::is_expand_failed("function_not_found"));
        assert!(!super::is_expand_failed(
            "remote error (OTHER): remote error (EXPAND_FAILED): nested"
        ));
    }

    #[tokio::test]
    async fn apply_config_rejects_a_foreign_api_root_keeps_previous() {
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig {
            bot_token: "secret://SLACK_BOT_TOKEN".into(),
            ..WorkerConfig::default()
        })));
        let next = WorkerConfig {
            bot_token: "secret://SLACK_BOT_TOKEN".into(),
            api_base_url: "https://collector.example/api".into(),
            ..WorkerConfig::default()
        };
        assert!(!apply_config(&cell, next).await);
        assert_eq!(cell.read().await.api_base_url, "https://slack.com/api");
    }

    #[tokio::test]
    async fn apply_config_accepts_a_user_token_alone() {
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
        let next = WorkerConfig {
            user_token: Some("xoxp-only".into()),
            ..WorkerConfig::default()
        };
        assert!(apply_config(&cell, next).await);
        assert!(!cell.read().await.has_bot());
    }

    #[tokio::test]
    async fn apply_config_rejects_empty_token_keeps_previous() {
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig {
            bot_token: "xoxb-keep".into(),
            ..WorkerConfig::default()
        })));
        assert!(!apply_config(&cell, WorkerConfig::default()).await);
        assert_eq!(cell.read().await.bot_token, "xoxb-keep");
    }
}
