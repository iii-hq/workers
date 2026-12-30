//! The entry in the `configuration` worker: read at the start, and again when
//! somebody changes it.

use std::sync::Arc;

use iii_chat_protocol::{ChatError, Res};
use iii_config_client::{EntrySpec, Reload};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::chat::Chat;
use crate::config::{self, CONFIG_DESCRIPTION, CONFIG_ID, CONFIG_NAME, ChatClientConfig};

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

async fn fetch(iii: &IIIClient) -> Result<ChatClientConfig, String> {
    Ok(iii_config_client::fetch(iii, config_id())
        .await?
        .map(|value| ChatClientConfig::read(&value))
        .unwrap_or_default())
}

pub async fn load(iii: &IIIClient, seed: Option<Value>) -> Result<ChatClientConfig, String> {
    let spec = EntrySpec {
        id: config_id(),
        form_id: CONFIG_ID,
        name: CONFIG_NAME,
        description: CONFIG_DESCRIPTION,
        schema: config::schema(),
        default_value: ChatClientConfig::default().to_json(),
    };
    let seed = seed.map(|value| ChatClientConfig::read(&value).to_json());
    iii_config_client::ensure(iii, &spec, seed).await?;
    fetch(iii).await
}

/// Opens the team of the settings when somebody changes them.
pub fn follow(chat: &Arc<Chat>) -> Reload {
    let state = chat.clone();
    iii_config_client::on_change(
        &chat.iii,
        config_id(),
        "chat-client::on-config-change",
        "Internal: the chat's settings changed.",
        move || {
            let chat = state.clone();
            async move {
                match fetch(&chat.iii).await {
                    Ok(next) => {
                        // The folder is read at the start only.
                        let mut config = chat.config.write().unwrap_or_else(|p| p.into_inner());
                        config.server = next.server;
                        drop(config);
                        chat.wake();
                    }
                    Err(error) => tracing::error!(error, "the settings could not be read"),
                }
            }
        },
    )
}

/// Remembers which team to open.
pub async fn choose(chat: &Chat, server: &str) -> Res<()> {
    let mut config = chat.config();
    if config.server == server {
        return Ok(());
    }
    config.server = server.to_owned();
    let set = CallRequest {
        timeout_ms: Some(10_000),
        ..CallRequest::new(
            "configuration::set",
            json!({ "id": config_id(), "value": config.to_json() }),
        )
    };
    chat.iii.call(set).await.map_err(|error| {
        tracing::error!(%error, "the settings could not be saved");
        ChatError::new(
            "SETTINGS",
            "The configuration worker did not save which team to open.",
        )
    })?;
    *chat.config.write().unwrap_or_else(|p| p.into_inner()) = config;
    Ok(())
}
