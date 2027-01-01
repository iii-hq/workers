//! The `reader` entry of the `configuration` worker: declared at the start, read, and followed.
use std::sync::{Arc, OnceLock};

use iii_config_client::{EntrySpec, Reload};
use iii_sdk::IIIClient;

use crate::config::{CONFIG_DESCRIPTION, CONFIG_ID, CONFIG_NAME, Live, Settings};

pub const RELOAD_FN_ID: &str = "reader::on-config-change";

/// `III_CONFIG_NAME` when Compose assigns one. The same for as long as the process lives.
pub fn config_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| CONFIG_ID.to_owned())
    })
}

pub async fn register(iii: &IIIClient) -> Result<(), String> {
    let spec = EntrySpec {
        id: config_id(),
        form_id: CONFIG_ID,
        name: CONFIG_NAME,
        description: CONFIG_DESCRIPTION,
        schema: Settings::schema(),
        default_value: Settings::default().to_json(),
    };
    iii_config_client::ensure(iii, &spec, None).await
}

/// Reads the settings and goes by them, if they hold.
pub async fn load(iii: &IIIClient, live: &Live) -> Result<(), String> {
    let stored = iii_config_client::fetch(iii, config_id()).await?;
    live.set(match stored {
        Some(value) => Settings::parse(&value)?,
        None => Settings::default(),
    });
    Ok(())
}

/// Reads them again after each change. Run the answer once, for a change made before anybody listened.
pub fn follow(iii: &Arc<IIIClient>, live: Arc<Live>) -> Reload {
    let engine = iii.clone();
    iii_config_client::on_change(
        iii,
        config_id(),
        RELOAD_FN_ID,
        "Internal: read the reader settings again after a change.",
        move || {
            let (engine, live) = (engine.clone(), live.clone());
            async move {
                if let Err(problem) = load(&engine, &live).await {
                    tracing::warn!(%problem, "keeping the settings in use");
                }
            }
        },
    )
}
