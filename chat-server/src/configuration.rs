//! The entry in the `configuration` worker: read at the start, and again when
//! somebody changes it.

use std::sync::Arc;

use iii_config_client::{EntrySpec, Reload};
use iii_sdk::IIIClient;
use serde_json::Value;

use crate::config::{self, CONFIG_DESCRIPTION, CONFIG_ID, CONFIG_NAME, ChatServerConfig};
use crate::door::Door;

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

async fn fetch(iii: &IIIClient) -> Result<ChatServerConfig, String> {
    Ok(iii_config_client::fetch(iii, config_id())
        .await?
        .map(|value| ChatServerConfig::read(&value))
        .unwrap_or_default())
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
    fetch(iii).await
}

/// Lets the person of this machine in or out when somebody changes that. The folder and the size of a file are read at
/// the start only: the database is open by then.
pub fn follow(iii: &Arc<IIIClient>, door: &Arc<Door>) -> Reload {
    let (client, door) = (iii.clone(), door.clone());
    iii_config_client::on_change(
        iii,
        config_id(),
        "chat-server::on-config-change",
        "Internal: the chat server's settings changed.",
        move || {
            let (iii, door) = (client.clone(), door.clone());
            async move {
                match fetch(&iii).await {
                    Ok(next) => door.let_host_chat(next.host_can_chat).await,
                    Err(error) => tracing::error!(error, "the settings could not be read"),
                }
            }
        },
    )
}
