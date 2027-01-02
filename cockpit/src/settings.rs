//! The worker's settings, which the configuration worker keeps and the iii app
//! shows.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use iii_config_client::{EntrySpec, ensure, fetch, on_change};
use iii_sdk::IIIClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

const ON_CHANGE_FN: &str = "cockpit::on-config-change";
/// The form that an app has for them, and the entry where nobody named another.
const FORM: &str = "cockpit";
const RETRY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Settings {
    /// Widgets that agents write: small screens in a conversation that you can
    /// keep on the Dashboard.
    pub widgets: Switch,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Switch {
    #[default]
    Off,
    On,
}

/// Which entry is this worker's: a supervisor that runs two of them names each.
fn entry() -> &'static str {
    static ENTRY: OnceLock<String> = OnceLock::new();
    ENTRY.get_or_init(|| {
        let named = std::env::var("III_CONFIG_NAME").unwrap_or_default();
        match named.trim() {
            "" => FORM.to_string(),
            named => named.to_string(),
        }
    })
}

fn spec() -> EntrySpec {
    EntrySpec {
        id: entry(),
        form_id: FORM,
        name: "Cockpit",
        description: "What agents may bring to the iii app.",
        schema: schema(),
        default_value: json!(Settings::default()),
    }
}

fn schema() -> Value {
    json!(schemars::schema_for!(Settings))
}

/// The settings, now and after each change. What they are without is what they
/// are until they are read; one that can't be read changes nothing.
pub fn follow(iii: &Arc<IIIClient>) -> watch::Receiver<Settings> {
    let (told, settings) = watch::channel(Settings::default());
    let engine = iii.clone();
    let read = move || {
        let (engine, told) = (engine.clone(), told.clone());
        async move {
            let now = match fetch(&engine, entry()).await {
                Ok(stored) => serde_json::from_value(stored.unwrap_or_else(|| json!({})))
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error),
            };
            match now {
                Ok(now) => {
                    told.send_if_modified(|last| {
                        let changed = *last != now;
                        *last = now;
                        changed
                    });
                }
                Err(error) => tracing::error!(%error, "the settings stay as they were"),
            }
        }
    };
    let about = "Internal: reads the settings of this worker again when they change.";
    let reload = on_change(iii, entry(), ON_CHANGE_FN, about, read);
    let iii = iii.clone();
    tokio::spawn(async move {
        while let Err(error) = ensure(&iii, &spec(), None).await {
            tracing::warn!(%error, "the settings can't be read yet");
            tokio::time::sleep(RETRY).await;
        }
        reload.run().await;
    });
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_widget_of_an_agent_is_off_until_somebody_turns_it_on() {
        assert_eq!(json!(Settings::default()), json!({ "widgets": "off" }));
        let read = |stored: Value| serde_json::from_value::<Settings>(stored).unwrap();
        assert_eq!(read(json!({})), Settings::default());
        assert_eq!(read(json!({ "widgets": "on" })).widgets, Switch::On);
        // One of a later version.
        assert_eq!(read(json!({ "later": 1 })), Settings::default());
        assert_eq!(schema()["properties"]["widgets"]["default"], "off");
    }
}
