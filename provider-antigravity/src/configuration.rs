//! The worker's configuration entry (one optional setting, `agy_bin`) through
//! `iii-config-client`. Best effort: until the configuration worker answers,
//! the worker runs on AGY_BIN and the defaults and retries in the background.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use iii_config_client::EntrySpec;
use iii_sdk::IIIClient;
use serde_json::{Value, json};

use crate::WORKER_ID;

/// The ADE finds the injected settings form by this family, whatever the entry id.
pub const UI_FORM: &str = WORKER_ID;
pub const CONFIG_FN_ID: &str = "provider-antigravity::on-config-change";
const CONFIG_NAME: &str = "Antigravity";
const CONFIG_DESCRIPTION: &str =
    "Antigravity CLI (agy) setup: install, sign in, models, and an optional agy path.";
const RETRY: Duration = Duration::from_millis(1_000);
const MAX_RETRY: Duration = Duration::from_millis(30_000);

/// Compose names the entry `<namespace>-<container>` through III_CONFIG_NAME.
pub fn resolve_config_id(assigned: Option<String>) -> String {
    assigned
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| WORKER_ID.to_string())
}

/// The entry id, resolved once per process.
pub fn config_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| resolve_config_id(std::env::var("III_CONFIG_NAME").ok()))
}

pub fn schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "agy_bin": {
                "type": "string",
                "maxLength": 4096,
                // absolute path or empty: a relative path would depend on the worker's cwd
                "pattern": "^$|^/",
                "default": "",
                "description": "Absolute path of the agy binary. Empty: AGY_BIN, then ~/.local/bin/agy, then agy on PATH.",
            },
        },
    })
}

/// The `agy_bin` setting of a stored value; anything else reads as empty (auto).
pub fn agy_bin(value: Option<&Value>) -> String {
    value
        .and_then(|value| value.get("agy_bin"))
        .and_then(Value::as_str)
        .map(|bin| bin.trim().to_string())
        .unwrap_or_default()
}

/// Creates the entry (keeping any stored value), applies the stored setting,
/// and applies it again on every save. Failures are warned, never returned.
pub async fn watch_config<F>(iii: Arc<IIIClient>, apply: F)
where
    F: Fn(String) + Send + Sync + 'static,
{
    let apply = Arc::new(apply);
    if ready(&iii, apply.as_ref()).await {
        return watch(iii, apply).await;
    }
    // The engine can take longer than the call timeout to accept the connection
    // (restart, slow boot): retry with backoff, applying the value when it comes.
    tokio::spawn(async move {
        let mut delay = RETRY;
        loop {
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(MAX_RETRY);
            if ready(&iii, apply.as_ref()).await {
                break;
            }
        }
        tracing::info!("{}: configuration available", config_id());
        watch(iii, apply).await;
    });
}

/// `ensure` keeps a stored value, so a retry is safe.
async fn ready<F: Fn(String)>(iii: &IIIClient, apply: &F) -> bool {
    let entry = EntrySpec {
        id: config_id(),
        form_id: UI_FORM,
        name: CONFIG_NAME,
        description: CONFIG_DESCRIPTION,
        schema: schema(),
        default_value: json!({ "agy_bin": "" }),
    };
    if let Err(error) = iii_config_client::ensure(iii, &entry, None).await {
        tracing::warn!(
            "{}: configuration unavailable, using AGY_BIN and defaults for now: {error}",
            config_id()
        );
        return false;
    }
    reload(iii, apply).await
}

async fn reload<F: Fn(String)>(iii: &IIIClient, apply: &F) -> bool {
    match iii_config_client::fetch(iii, config_id()).await {
        Ok(value) => {
            apply(agy_bin(value.as_ref()));
            true
        }
        Err(error) => {
            tracing::warn!(
                "{}: configuration::get failed, keeping the current settings: {error}",
                config_id()
            );
            false
        }
    }
}

async fn watch<F>(iii: Arc<IIIClient>, apply: Arc<F>)
where
    F: Fn(String) + Send + Sync + 'static,
{
    let engine = iii.clone();
    let reload_on_change = iii_config_client::on_change(
        &iii,
        config_id(),
        CONFIG_FN_ID,
        "Internal: reload provider-antigravity settings when they change.",
        move || {
            let (engine, apply) = (engine.clone(), apply.clone());
            // the event never carries the value; a save is not lost to a configuration outage
            async move {
                let mut delay = RETRY;
                while !reload(&engine, apply.as_ref()).await {
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(MAX_RETRY);
                }
            }
        },
    );
    // An update between the first read and the observer reached no one. Off
    // the boot path: the value was already applied once, and this pass retries.
    tokio::spawn(async move { reload_on_change.run().await });
}
