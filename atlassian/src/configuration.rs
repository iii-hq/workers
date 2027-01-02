//! The `atlassian` entry of the `configuration` worker: declared at the start, read, and followed.
use std::sync::{Arc, OnceLock};

use iii_config_client::{EntrySpec, Reload};
use iii_sdk::IIIClient;

use crate::config::{AtlassianConfig, CONFIG_DESCRIPTION, CONFIG_ID, CONFIG_NAME, Live};

pub const RELOAD_FN_ID: &str = "atlassian::on-config-change";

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
        schema: AtlassianConfig::schema(),
        default_value: AtlassianConfig::default().to_json(),
    };
    iii_config_client::ensure(iii, &spec, None)
        .await
        .map_err(|_| "the atlassian settings could not be registered".to_owned())
}

/// Reads the settings and goes by them, if they hold ([`Live::apply`]).
pub async fn load(iii: &IIIClient, live: &Live) -> Result<(), String> {
    // The error's text may quote the settings.
    let stored = iii_config_client::fetch(iii, config_id())
        .await
        .map_err(|_| "the atlassian settings could not be read".to_owned())?;
    live.apply(&stored.unwrap_or_else(|| AtlassianConfig::default().to_json()));
    Ok(())
}

/// Reads them again after each change. Run the answer once, for a change made before anybody listened.
pub fn follow(iii: &Arc<IIIClient>, live: Arc<Live>) -> Reload {
    let engine = iii.clone();
    iii_config_client::on_change(
        iii,
        config_id(),
        RELOAD_FN_ID,
        "Internal: read the atlassian settings again after a change.",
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
