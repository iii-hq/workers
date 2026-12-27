//! Registers the entry with the `configuration` worker and reads it once:
//! both settings take a restart, as the database is open by then.

use iii_config_client::EntrySpec;
use iii_sdk::IIIClient;
use serde_json::Value;

use crate::config::{self, CONFIG_DESCRIPTION, CONFIG_ID, CONFIG_NAME, ChatServerConfig};

/// The entry's id: the one Compose assigned, or the worker's own.
fn config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| CONFIG_ID.to_string())
    })
}

pub async fn load(iii: &IIIClient, seed: Option<Value>) -> Result<ChatServerConfig, String> {
    let spec = EntrySpec {
        id: config_id(),
        form_id: CONFIG_ID,
        name: CONFIG_NAME,
        description: CONFIG_DESCRIPTION,
        schema: config::schema(),
        default_value: ChatServerConfig::default().to_json(),
    };
    let seed = seed.map(|value| ChatServerConfig::read(&value).to_json());
    iii_config_client::ensure(iii, &spec, seed).await?;
    Ok(iii_config_client::fetch(iii, config_id())
        .await?
        .map(|value| ChatServerConfig::read(&value))
        .unwrap_or_default())
}
