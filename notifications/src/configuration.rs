//! The Notifications entry in Settings. A first read that fails leaves
//! questions loud. A later one leaves the last good answer in place.

use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use iii_config_client::{EntrySpec, ensure, fetch, on_change};
use iii_sdk::IIIClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::functions::Notifications;

const FORM: &str = "notifications";

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// When an agent switches a chat off or you remove an exception in the chat,
    /// questions, approvals, failures and usage limits still ring until you silence
    /// them too in the console. If the worker started with --questions-stay-loud,
    /// they ring even with this switch off.
    pub questions_stay_loud: bool,
}

fn spec() -> EntrySpec {
    static ID: OnceLock<String> = OnceLock::new();
    let id = ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| FORM.into())
    });
    let default_value = json!(Config::default());
    let mut schema = json!(schemars::schema_for!(Config));
    schema["example"] = default_value.clone();
    EntrySpec {
        id,
        form_id: FORM,
        name: "Notifications",
        description: "With --questions-stay-loud, questions keep their sound even when this \
                      setting is off.",
        schema,
        default_value,
    }
}

fn read(value: Option<Value>) -> Option<Config> {
    serde_json::from_value(value.filter(Value::is_object)?).ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
    First,
    Ready,
    Failed,
}

/// Notices must work even when configuration is away. Register the observer
/// now and let the background task do the first read and retry failed reads.
pub(crate) fn observe(
    iii: &Arc<IIIClient>,
    all: &Arc<Notifications>,
    retry: Duration,
) -> impl Future<Output = ()> + Send + use<> {
    let entry = Arc::new(spec());
    let engine = Arc::downgrade(iii);
    let worker = Arc::downgrade(all);
    let (status, mut reads) = watch::channel(Read::First);
    let reload = on_change(
        iii,
        entry.id,
        "notifications::on-config-change",
        "Internal: read the Notifications setting again.",
        move || {
            let entry = entry.clone();
            let status = status.clone();
            let engine = engine.upgrade();
            let worker = worker.upgrade();
            async move {
                let (Some(iii), Some(all)) = (engine, worker) else {
                    return;
                };
                // After an outage the entry itself may be gone.
                let register = *status.borrow() != Read::Ready;
                let config = if register && ensure(&iii, &entry, None).await.is_err() {
                    None
                } else {
                    read(fetch(&iii, entry.id).await.ok().flatten())
                };
                if let Some(config) = config {
                    all.apply_config(config);
                    status.send_replace(Read::Ready);
                } else if status.send_replace(Read::Failed) != Read::Failed {
                    tracing::warn!("could not read Notifications settings, trying again");
                }
            }
        },
    );
    async move {
        reload.run().await;
        while reads.wait_for(|read| *read == Read::Failed).await.is_ok() {
            tokio::time::sleep(retry).await;
            if *reads.borrow() == Read::Failed {
                reload.run().await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_off_and_an_unreadable_setting_is_not_a_default() {
        let entry = spec();
        assert_eq!(entry.default_value, json!({ "questions_stay_loud": false }));
        assert!(!read(Some(entry.default_value)).unwrap().questions_stay_loud);
        assert!(read(None).is_none());
        assert!(read(Some(json!([false]))).is_none());
        assert!(read(Some(json!({ "questions_stay_loud": "no" }))).is_none());
    }
}
