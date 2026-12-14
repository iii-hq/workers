//! Integration with the builtin `configuration` worker (plumbing shared via
//! `crates/config-client`): register the `PushClientConfig` schema and an
//! optional seed at boot, read the authoritative value, and re-read it on
//! every `configuration:updated` of the entry. Every field hot-reloads; a
//! value that does not parse keeps the configuration in force.

use std::sync::Arc;

use iii_config_client as config_client;
use iii_sdk::IIIClient;

use crate::config::PushClientConfig;
use crate::service::PushClient;

pub const DEFAULT_CONFIG_ID: &str = "push-client";
pub const CONFIG_FN_ID: &str = "push-client::on-config-change";

/// The configuration entry this worker owns: `III_CONFIG_NAME` when a
/// supervisor set it (two instances then keep separate entries), else
/// `push-client`.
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

fn spec() -> config_client::EntrySpec {
    config_client::EntrySpec {
        id: config_id(),
        form_id: DEFAULT_CONFIG_ID,
        name: "push-client",
        description: "The push relays this engine may post to (allowed_relay_hosts) and the request timeout, for the push-client worker.",
        schema: PushClientConfig::json_schema(),
        default_value: PushClientConfig::default().to_json(),
    }
}

/// Register the schema and seed the built-in default (or a `--config` seed)
/// atomically: the candidate is installed only when nothing is stored yet.
pub async fn register_config(
    iii: &IIIClient,
    seed: Option<&PushClientConfig>,
) -> Result<(), String> {
    config_client::ensure(iii, &spec(), seed.map(PushClientConfig::to_json)).await
}

pub async fn fetch_config(iii: &IIIClient) -> Result<PushClientConfig, String> {
    match config_client::fetch(iii, config_id()).await? {
        Some(value) => PushClientConfig::from_json(&value),
        None => Ok(PushClientConfig::default()),
    }
}

/// Register `push-client::on-config-change` and observe
/// `configuration::on-updated` with it.
pub fn register_config_observer(
    iii: &Arc<IIIClient>,
    client: Arc<PushClient>,
) -> config_client::Reload {
    let engine = iii.clone();
    config_client::on_change(
        iii,
        config_id(),
        CONFIG_FN_ID,
        "Internal: reload the push-client settings from the authoritative configuration on change.",
        move || {
            let (engine, client) = (engine.clone(), client.clone());
            async move {
                let applied = match fetch_config(&engine).await {
                    Ok(config) => client.apply(config),
                    Err(error) => Err(error),
                };
                match applied {
                    Ok(()) => tracing::info!(
                        hosts = ?client.config().allowed_relay_hosts,
                        "push-client configuration applied"
                    ),
                    Err(error) => {
                        tracing::error!(error = %error, "push-client configuration not applied; keeping the previous one")
                    }
                }
            }
        },
    )
}
