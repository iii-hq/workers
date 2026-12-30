//! The settings entry: declared once, read again on every change.
use std::sync::{Arc, OnceLock};

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::config::WritingConfig;

/// A call takes the inner `Arc` once, so a change never reaches one in flight.
pub type SharedConfig = Arc<RwLock<Arc<WritingConfig>>>;

const FORM_ID: &str = "writing";
pub const CONFIG_FN_ID: &str = "writing::on-config-change";

pub fn config_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| FORM_ID.into())
    })
}

pub fn new_cell(config: WritingConfig) -> SharedConfig {
    Arc::new(RwLock::new(Arc::new(config)))
}

pub async fn register_config(iii: &IIIClient) -> Result<(), String> {
    let spec = iii_config_client::EntrySpec {
        id: config_id(),
        form_id: FORM_ID,
        name: "Writing",
        description: "Which small model writes titles, drafts and other short texts, and your style and rules for them.",
        schema: WritingConfig::json_schema(),
        // Only what the person sets is saved, so a later version's defaults
        // reach them too.
        default_value: json!({}),
    };
    iii_config_client::ensure(iii, &spec, None).await
}

pub async fn fetch_config(iii: &IIIClient) -> Result<WritingConfig, String> {
    let stored = match iii_config_client::fetch(iii, config_id()).await {
        Err(error) if names_an_unset_variable(&error) => Some(as_written(iii).await?),
        read => read?,
    };
    match stored {
        Some(value) => WritingConfig::from_json(&value),
        None => Ok(WritingConfig::default()),
    }
}

/// The engine saves a text with `${ticket}` in it, but doesn't hand it out
/// while no such variable is set. In a template that is just text, and no
/// reason to stop.
fn names_an_unset_variable(error: &str) -> bool {
    error.contains("remote error (EXPAND_FAILED):")
}

async fn as_written(iii: &IIIClient) -> Result<Value, String> {
    let request = CallRequest {
        timeout_ms: Some(5_000),
        ..CallRequest::new(
            "configuration::get",
            json!({ "id": config_id(), "raw": true }),
        )
    };
    let mut stored = iii
        .call(request.namespace("default"))
        .await
        .map_err(|error| error.to_string())?;
    Ok(stored["value"].take())
}

/// Follow the entry. Run the returned reload once at boot: it closes the gap
/// before the observer is active.
pub fn observe_config_changes(
    iii: &Arc<IIIClient>,
    cell: SharedConfig,
) -> iii_config_client::Reload {
    let engine = iii.clone();
    iii_config_client::on_change(
        iii,
        config_id(),
        CONFIG_FN_ID,
        "Internal: read the writing settings again.",
        move || {
            let (engine, cell) = (engine.clone(), cell.clone());
            async move {
                match fetch_config(&engine).await {
                    Ok(config) => *cell.write().await = Arc::new(config),
                    Err(error) => {
                        tracing::warn!(%error, "keeping the previous writing settings");
                    }
                }
            }
        },
    )
}
