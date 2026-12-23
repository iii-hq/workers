//! The settings, as the `configuration` worker keeps them.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use iii_config_client::{EntrySpec, Reload};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Map, Value, json};

use crate::config::Config;
use crate::error::{Res, codes, refuse};
use crate::worker::{Keeper, Worker};

const FORM_ID: &str = "canvas";
const CONFIG_FN_ID: &str = "canvas::on-config-change";
const TIMEOUT_MS: u64 = 10_000;
/// The configuration worker may still be starting.
const TRIES: u32 = 3;
const BETWEEN: Duration = Duration::from_millis(500);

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

/// To the configuration worker, which is in the engine's own namespace.
async fn ask(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    let call = CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(TIMEOUT_MS),
    };
    iii.call(call.namespace("default")).await
}

/// Whether an entry is a canvas worker's: its form says so, whatever id it was
/// given. One with no form says it by its id or its name.
fn is_ours(id: &str, entry: &Value) -> bool {
    let is = |text: &Value| {
        text.as_str()
            .is_some_and(|text| text.eq_ignore_ascii_case(FORM_ID))
    };
    match &entry["metadata"]["ui_form"] {
        // Compose names it <namespace>-<container>.
        Value::Null => id == FORM_ID || id.ends_with("-canvas") || is(&entry["name"]),
        form => is(form),
    }
}

/// Declaring writes a name, a description and a form over what is there, and
/// `III_CONFIG_NAME` can name any entry: one of another worker is left alone.
async fn keep_off_others(iii: &IIIClient) -> Result<(), String> {
    let id = config_id();
    let mut tries = 1;
    let entry = loop {
        match ask(iii, "configuration::schema", json!({ "id": id })).await {
            Ok(entry) => break entry,
            Err(Error::Remote { code, .. }) if code == "NOT_FOUND" => return Ok(()),
            Err(error) if tries == TRIES => {
                return Err(format!(
                    "whose the entry \"{id}\" is can't be read: {error}"
                ));
            }
            Err(_) => tries += 1,
        }
        tokio::time::sleep(BETWEEN).await;
    };
    if is_ours(id, &entry) {
        return Ok(());
    }
    let name = entry["name"].as_str().unwrap_or_default();
    Err(format!(
        "the entry \"{id}\" of the engine's configuration is another worker's ({name}), and nothing was written in it. \
         Give this worker one of its own in III_CONFIG_NAME (config_name in worker-compose.yaml)"
    ))
}

/// Declares the settings, with the values they begin with.
pub async fn declare(iii: &IIIClient) -> Result<(), String> {
    keep_off_others(iii).await?;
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
        ask(&self.0, function_id, payload).await.map_err(|error| {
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
    fn an_entry_of_another_worker_is_told_from_a_canvass() {
        let entry =
            |form: Value, name: &str| json!({ "name": name, "metadata": { "ui_form": form } });
        // A supervisor gives it any id.
        assert!(is_ours("canvas-team-a", &entry(json!("canvas"), "Canvas")));
        assert!(is_ours("canvas-team-a", &json!({ "name": "Canvas" })));
        for id in ["canvas", "default-canvas"] {
            assert!(is_ours(id, &json!({ "name": "Drawings" })), "{id}");
        }
        assert!(!is_ours(
            "llm-router",
            &entry(json!("llm-router"), "LLM Router")
        ));
        assert!(!is_ours("harness-chat", &json!({ "name": "Harness chat" })));
        assert!(!is_ours("canvas", &entry(json!("harness"), "Canvas")));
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
