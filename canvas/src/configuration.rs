//! The settings, as the `configuration` worker keeps them.

use std::sync::{Arc, OnceLock};

use iii_config_client::{EntrySpec, Reload};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::json;

use crate::config::Config;
use crate::error::{Res, codes, refuse};
use crate::worker::{Keeper, Worker};

const FORM_ID: &str = "canvas";
const CONFIG_FN_ID: &str = "canvas::on-config-change";
const TIMEOUT_MS: u64 = 10_000;

/// The entry this worker owns: what a supervisor says, else its own name.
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

/// Declares the settings, with the values they begin with.
pub async fn declare(iii: &IIIClient) -> Result<(), String> {
    let spec = EntrySpec {
        id: config_id(),
        form_id: FORM_ID,
        name: "Canvas",
        description: "Where the canvases are kept, for how long, and what they may fetch.",
        schema: Config::json_schema(),
        default_value: Config::default().to_json(),
    };
    iii_config_client::ensure(iii, &spec, None).await
}

pub async fn fetch(iii: &IIIClient) -> Result<Config, String> {
    match iii_config_client::fetch(iii, config_id()).await? {
        Some(value) => Config::from_json(&value),
        None => Ok(Config::default()),
    }
}

/// Takes the settings again whenever somebody saves them.
pub fn follow(iii: &Arc<IIIClient>, worker: &Arc<Worker>) -> Reload {
    let (engine, worker) = (iii.clone(), worker.clone());
    iii_config_client::on_change(
        iii,
        config_id(),
        CONFIG_FN_ID,
        "Internal: reads the canvas settings again when they change.",
        move || {
            let (engine, worker) = (engine.clone(), worker.clone());
            async move {
                match fetch(&engine).await {
                    Ok(settings) => worker.set(settings),
                    Err(error) => tracing::warn!("the settings stay as they were: {error}"),
                }
            }
        },
    )
}

pub struct Configuration(pub Arc<IIIClient>);

#[async_trait::async_trait]
impl Keeper for Configuration {
    async fn save(&self, settings: &Config) -> Res<()> {
        let call = CallRequest {
            function_id: "configuration::set".to_string(),
            payload: json!({ "id": config_id(), "value": settings.to_json() }),
            action: None,
            timeout_ms: Some(TIMEOUT_MS),
        };
        let saved = self.0.call(call).await;
        saved.map(|_| ()).map_err(|error| {
            refuse(
                codes::OFFLINE,
                format!("the settings can't be saved: {error}"),
            )
        })
    }
}
