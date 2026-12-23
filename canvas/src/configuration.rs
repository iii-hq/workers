//! The settings, as the `configuration` worker keeps them.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use iii_config_client::{EntrySpec, Reload};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Map, Value, json};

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

/// What is stored that isn't a setting of this worker stays there: whose it is
/// isn't known here.
pub async fn fetch(iii: &IIIClient) -> Result<Config, String> {
    let Some(stored) = iii_config_client::fetch(iii, config_id()).await? else {
        return Ok(Config::default());
    };
    let strange = Config::strange(&stored).join(", ");
    if is_news(&strange) {
        tracing::warn!(
            "the stored settings have what this worker doesn't know, and leaves alone: {strange}"
        );
    }
    Config::from_json(&stored)
}

/// The settings are read several times as the worker starts, and again at each
/// change: the same words are said once.
fn is_news(strange: &str) -> bool {
    static SAID: Mutex<String> = Mutex::new(String::new());
    let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    let news = *said != strange;
    strange.clone_into(&mut said);
    news && !strange.is_empty()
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

impl Configuration {
    async fn ask(&self, function_id: &str, payload: Value) -> Res<Value> {
        let call = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(TIMEOUT_MS),
        };
        self.0.call(call).await.map_err(|error| {
            tracing::warn!("{function_id} for the canvas settings: {error}");
            refuse(
                codes::OFFLINE,
                format!("the settings can't be saved: {error}"),
            )
        })
    }
}

#[async_trait::async_trait]
impl Keeper for Configuration {
    async fn save(&self, changed: &Map<String, Value>) -> Res<()> {
        // As it was written, with its `${VAR}`: only what changes is touched.
        let raw = json!({ "id": config_id(), "raw": true });
        let stored = self.ask("configuration::get", raw).await?;
        let new = json!({ "id": config_id(), "value": with(&stored["value"], changed) });
        self.ask("configuration::set", new).await.map(|_| ())
    }
}

fn with(stored: &Value, changed: &Map<String, Value>) -> Value {
    let mut all = stored.as_object().cloned().unwrap_or_default();
    all.extend(changed.clone());
    Value::Object(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_strange_is_said_once() {
        assert!(!is_news(""));
        assert!(is_news("max_list"));
        assert!(!is_news("max_list"));
        assert!(is_news("max_list, other"));
        // Gone, and back.
        assert!(!is_news(""));
        assert!(is_news("max_list"));
    }

    #[test]
    fn saving_one_setting_leaves_the_rest_as_it_was_written() {
        let stored = json!({ "theirs": "x", "keep_days": 7, "data_dir": "${HOME}/canvas" });
        let changed = json!({ "keep_days": 30, "exports_folder": null });
        assert_eq!(
            with(&stored, changed.as_object().unwrap()),
            json!({ "theirs": "x", "keep_days": 30, "data_dir": "${HOME}/canvas", "exports_folder": null })
        );
        assert_eq!(with(&Value::Null, changed.as_object().unwrap()), changed);
    }
}
