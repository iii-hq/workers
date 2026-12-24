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

/// Asks the configuration worker, or what a test has in its place.
trait Asks: AsyncFn(&str, Value) -> Result<Value, Error> {}
impl<T: AsyncFn(&str, Value) -> Result<Value, Error>> Asks for T {}

/// Whether nobody else can have an entry of this id: it is this worker's name,
/// or the one compose makes of the container it starts,
/// `<namespace>-<container>`. An earlier version wrote it, however long ago.
fn is_own(id: &str, var: impl Fn(&str) -> Option<String>) -> bool {
    let made = || {
        Some(format!(
            "{}-{}",
            var("III_NAMESPACE")?,
            var("III_WORKER_NAME")?
        ))
    };
    id == FORM_ID || made().is_some_and(|made| made == id)
}

/// Whether an entry somebody else could have is a canvas worker's: its form
/// says so. One with no form says it by its name, and only one with neither by
/// its id.
fn is_ours(id: &str, entry: &Value) -> bool {
    let is = |text: &Value| {
        text.as_str()
            .is_some_and(|text| text.eq_ignore_ascii_case(FORM_ID))
    };
    match &entry["metadata"]["ui_form"] {
        Value::Null => match entry["name"].as_str() {
            None | Some("") => id.ends_with("-canvas"),
            Some(_) => is(&entry["name"]),
        },
        form => is(form),
    }
}

/// Declaring writes a name, a description and a form over what is there, and
/// `III_CONFIG_NAME` can name any entry: one of another worker is left alone.
async fn keep_off_others(id: &str, ask: &impl Asks) -> Result<(), String> {
    let mut tries = 1;
    let entry = loop {
        match ask("configuration::schema", json!({ "id": id })).await {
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

/// Lets go of the values this version can't use, and says which: one of them is
/// enough for the engine to give none of the entry, and an update would leave it
/// without its canvas. What is no setting of this worker hinders nothing, and
/// stays.
async fn let_go_of_unfit(id: &str, ask: &impl Asks) -> Result<Vec<String>, String> {
    let words = |error: Error| format!("the entry \"{id}\" can't be put right: {error}");
    let raw = json!({ "id": id, "raw": true });
    let entry = ask("configuration::get", raw).await.map_err(words)?;
    let mut gone = Vec::new();
    let mut stored = match entry["value"].clone() {
        Value::Object(stored) => stored,
        Value::Null => return Ok(gone),
        other => {
            gone.push(format!("all of it, {other}"));
            Map::new()
        }
    };
    // What a `${VAR}` stands for only the engine knows, and it says so of all
    // of them at once: the folder of the canvases is the last one to go.
    let has_var = |value: &Value| value.as_str().is_some_and(|text| text.contains("${"));
    let (mut unsure, plain): (Vec<_>, Vec<_>) = Config::names()
        .into_iter()
        .filter(|name| stored.contains_key(name))
        .partition(|name| has_var(&stored[name]));
    unsure.sort_by_key(|name| name != "data_dir");
    let mut unfit = Config::unfit(&stored);
    unfit.retain(|name| plain.contains(name));
    loop {
        for name in &unfit {
            let value = stored.remove(name).unwrap_or_default();
            gone.push(format!("{name}, {value}"));
        }
        if !gone.is_empty() {
            let new = json!({ "id": id, "value": stored });
            ask("configuration::set", new).await.map_err(words)?;
        }
        unfit = match ask("configuration::get", json!({ "id": id })).await {
            Ok(entry) => match &entry["value"] {
                Value::Object(expanded) => Config::unfit(expanded),
                _ => Vec::new(),
            },
            Err(Error::Remote { code, .. }) if code == "SCHEMA_INVALID" => {
                unsure.pop().into_iter().collect()
            }
            // Whatever else it is, reading the settings says it.
            Err(_) => Vec::new(),
        };
        unfit.retain(|name| stored.contains_key(name));
        if unfit.is_empty() {
            return Ok(gone);
        }
    }
}

/// Declares the settings, with the values they begin with.
pub async fn declare(iii: &IIIClient) -> Result<(), String> {
    let ask = async |function: &str, payload: Value| ask(iii, function, payload).await;
    if !is_own(config_id(), |name| std::env::var(name).ok()) {
        keep_off_others(config_id(), &ask).await?;
    }
    let spec = EntrySpec {
        id: config_id(),
        form_id: FORM_ID,
        name: "Canvas",
        description: "Where the canvases are kept, for how long, and what they may fetch.",
        schema: Config::json_schema(),
        default_value: Config::default().to_json(),
    };
    iii_config_client::ensure(iii, &spec, None).await?;
    for gone in let_go_of_unfit(config_id(), &ask).await? {
        tracing::warn!(
            "a stored setting had a value this version can't use, and has its default now: {gone}"
        );
    }
    Ok(())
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
        assert!(is_ours("team-canvas", &json!({ "name": "" })));
        // The end of an id is nobody's name.
        for theirs in ["Other worker", "other-canvas"] {
            let entry = json!({ "name": theirs });
            assert!(!is_ours("other-canvas", &entry), "{theirs}");
        }
        assert!(!is_ours("drawings", &json!({ "name": "" })));
        assert!(!is_ours(
            "llm-router",
            &entry(json!("llm-router"), "LLM Router")
        ));
        assert!(!is_ours("harness-chat", &json!({ "name": "Harness chat" })));
        assert!(!is_ours(
            "default-canvas",
            &entry(json!("harness"), "Canvas")
        ));
    }

    #[test]
    fn the_entry_compose_made_for_it_is_its_own() {
        let var = |name: &str| match name {
            "III_NAMESPACE" => Some("shop".to_string()),
            "III_WORKER_NAME" => Some("canvas".to_string()),
            _ => None,
        };
        assert!(is_own("canvas", |_| None) && is_own("canvas", var));
        assert!(is_own("shop-canvas", var));
        for other in ["default-canvas", "other-canvas", "shop-harness", "shop"] {
            assert!(!is_own(other, var) && !is_own(other, |_| None), "{other}");
        }
    }

    /// As the engine's own does: a value the schema doesn't take makes it give
    /// none of the entry, and a `${VAR}` is a number when it looks like one.
    struct Stored(Mutex<Value>);

    impl Stored {
        fn value(&self) -> Value {
            self.0.lock().unwrap()["value"].clone()
        }

        fn expanded(&self) -> Result<Value, Error> {
            let mut value = self.value();
            for one in value.as_object_mut().into_iter().flatten() {
                *one.1 = match one.1.as_str() {
                    Some("${DAYS}") => json!(12),
                    Some("${WORD}") => json!("long"),
                    Some("${HOME}/canvas") => json!("/home/ana/canvas"),
                    _ => continue,
                };
            }
            let schema = Config::json_schema();
            let is = |name: &str, value: &Value| match schema["properties"][name]["type"].as_str() {
                Some("integer") => value.is_u64(),
                Some("boolean") => value.is_boolean(),
                Some("string") => value.is_string(),
                _ => true,
            };
            match value.as_object() {
                Some(all) if all.iter().all(|(name, value)| is(name, value)) => Ok(value),
                _ => Err(Error::Remote {
                    code: "SCHEMA_INVALID".to_string(),
                    message: "schema validation failed".to_string(),
                    stacktrace: None,
                }),
            }
        }

        async fn ask(&self, function: &str, payload: Value) -> Result<Value, Error> {
            match function {
                "configuration::schema" => Ok(self.0.lock().unwrap().clone()),
                "configuration::get" if payload["raw"] == true => {
                    Ok(json!({ "value": self.value() }))
                }
                "configuration::get" => Ok(json!({ "value": self.expanded()? })),
                "configuration::set" => {
                    self.0.lock().unwrap()["value"] = payload["value"].clone();
                    Ok(json!({}))
                }
                other => panic!("{other}"),
            }
        }
    }

    /// Starts over an entry of another form with this value. What it starts
    /// with, what is stored then, and what it let go of.
    async fn started_over(value: Value) -> (Config, Value, Vec<String>) {
        let entry =
            json!({ "name": "Diagrams", "metadata": { "ui_form": "diagrams" }, "value": value });
        let stored = Stored(Mutex::new(entry));
        let ask = async |function: &str, payload: Value| stored.ask(function, payload).await;
        assert!(keep_off_others("canvas-team-a", &ask).await.is_err());
        assert!(is_own("canvas", |_| None));
        let gone = let_go_of_unfit("canvas", &ask).await.unwrap();
        let settings = Config::from_json(&stored.expanded().unwrap()).unwrap();
        (settings, stored.value(), gone)
    }

    /// An update never leaves the engine without its canvas.
    #[tokio::test]
    async fn an_older_entry_called_canvas_is_taken_over() {
        let (settings, stored, gone) = started_over(json!({
            "max_list": 5, "theme": { "ink": "red" }, "keep_days": "long", "exports_folder": "screens",
            "fetch_google_fonts": false, "data_dir": "${HOME}/canvas",
        }))
        .await;
        assert_eq!(
            gone,
            [r#"exports_folder, "screens""#, r#"keep_days, "long""#]
        );
        assert_eq!(
            settings,
            Config {
                fetch_google_fonts: false,
                data_dir: "/home/ana/canvas".to_string(),
                ..Config::default()
            }
        );
        // What isn't this worker's hinders nothing, and stays.
        assert_eq!(
            stored,
            json!({ "max_list": 5, "theme": { "ink": "red" }, "fetch_google_fonts": false, "data_dir": "${HOME}/canvas" })
        );

        for nothing in [json!("a word"), json!([1, 2])] {
            let (settings, stored, gone) = started_over(nothing.clone()).await;
            assert_eq!((settings, stored), (Config::default(), json!({})));
            assert_eq!(gone, [format!("all of it, {nothing}")]);
        }
    }

    #[tokio::test]
    async fn a_variable_stays_unless_what_it_stands_for_is_no_use() {
        let fine = json!({ "keep_days": "${DAYS}", "data_dir": "${HOME}/canvas" });
        let (settings, stored, gone) = started_over(fine.clone()).await;
        assert_eq!((settings.keep_days, stored, gone), (12, fine, Vec::new()));

        let word = json!({ "keep_days": "${WORD}", "data_dir": "${HOME}/canvas" });
        let (settings, stored, gone) = started_over(word).await;
        assert_eq!(
            (settings.keep_days, gone),
            (90, vec![r#"keep_days, "${WORD}""#.to_string()])
        );
        assert_eq!(stored, json!({ "data_dir": "${HOME}/canvas" }));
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
