//! Integration with the builtin `configuration` worker (plumbing shared via
//! `crates/config-client`): register the `PushConfig` schema and an optional
//! seed at boot, read the authoritative value, and re-read it on every
//! `configuration:updated` of the entry. Every field hot-reloads; a value that
//! does not parse keeps the configuration in force.

use std::sync::Arc;

use iii_config_client as config_client;
use iii_sdk::IIIClient;

use crate::config::PushConfig;
use crate::functions::MockFunctions;
use crate::service::Push;

pub const DEFAULT_CONFIG_ID: &str = "push";
pub const CONFIG_FN_ID: &str = "push::on-config-change";

/// The configuration entry this worker owns: `III_CONFIG_NAME` when a
/// supervisor set it (two instances then keep separate entries), else `push`.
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
        name: "push",
        description: "Mode (live or mock), the APNs key and the FCM service account (secret:// or env:// references) for the push worker.",
        schema: PushConfig::json_schema(),
        default_value: PushConfig::default().to_json(),
    }
}

/// Register the schema and seed the built-in default (or a `--config` seed)
/// atomically: the candidate is installed only when nothing is stored yet.
pub async fn register_config(iii: &IIIClient, seed: Option<&PushConfig>) -> Result<(), String> {
    config_client::ensure(iii, &spec(), seed.map(PushConfig::to_json)).await
}

pub async fn fetch_config(iii: &IIIClient) -> Result<PushConfig, String> {
    match config_client::fetch(iii, config_id()).await? {
        Some(value) => PushConfig::from_json(&value),
        None => Ok(PushConfig::default()),
    }
}

/// Register `push::on-config-change` and observe `configuration::on-updated`
/// with it. Each delivery re-reads the entry and applies it; the returned
/// reload lets boot run one extra pass to close the fetch-to-observe gap.
pub fn register_config_observer(
    iii: &Arc<IIIClient>,
    push: Arc<Push>,
    mock: Arc<MockFunctions>,
) -> config_client::Reload {
    let engine = iii.clone();
    config_client::on_change(
        iii,
        config_id(),
        CONFIG_FN_ID,
        "Internal: reload the push settings from the authoritative configuration on change.",
        move || {
            let (engine, push, mock) = (engine.clone(), push.clone(), mock.clone());
            async move {
                let applied = match fetch_config(&engine).await {
                    Ok(config) => push.apply(config),
                    Err(error) => Err(error),
                };
                match applied {
                    Ok(()) => {
                        mock.reconcile(push.mode());
                        tracing::info!(mode = ?push.mode(), "push configuration applied");
                    }
                    Err(error) => {
                        tracing::error!(error = %error, "push configuration not applied; keeping the previous one")
                    }
                }
            }
        },
    )
}
