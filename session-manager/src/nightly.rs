//! When old tool output is deleted: once a night, while the setting is on. The
//! deleting itself is in `service/delete_output.rs`.
//!
//! **The setting** has a configuration entry of its own, next to the worker's.
//! The worker's own entry must parse, or the worker does not start, and when a
//! change of it does not parse the last good one stays in use. Both are wrong
//! here: a value this version cannot read must not stop the worker, and must
//! not leave the deletion on. In an entry of its own, everything but a clear
//! `true` is off. An older version, which refuses keys it does not know, never
//! sees it either. Whoever may call `configuration::set` can switch it on.
//!
//! **The schedule** is an observer of `cron::on-tick`, which exists only while
//! the setting is on. Its target has to be a registered function, and agents
//! may call every function by default. So [`TICK_FN`] starts a pass only for an
//! activation of that very observer. The engine stamps it on the invocation;
//! nothing a caller sends counts.

use std::sync::Arc;

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::protocol::Activation;
use iii_sdk::{
    CallRequest, Capture, IIIClient, ObserverHandle, ObserverState, RegisterFunction, Source,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cleanup::{MIN_TRANSCRIPT_BYTES, Others};
use crate::configuration::{self, AppState};
use crate::store::Connected;

/// The target of the nightly observer.
pub const TICK_FN: &str = "session::tool-output::on-night";
const CRON_ON_TICK_FN: &str = "cron::on-tick";
/// 03:00 UTC, the one zone `cron::on-tick` has. A night the cron worker was not
/// running is not made up for. Its timer stands still while the computer
/// sleeps, so the tick can come hours late, in the day.
const NIGHTLY: &str = "0 0 3 * * *";

/// The built-in id of the setting's entry, and its form in the console.
const DEFAULT_SETTING_ID: &str = "session-manager-cleanup";
const CALL_TIMEOUT_MS: u64 = 10_000;

/// The clean-up of old tool output.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CleanupConfig {
    /// Delete the output of old tool results, each night at 03:00 UTC, or later
    /// when the computer was asleep. This cannot be undone. Off by default.
    ///
    /// Output goes when its chat was compacted past it more than 2 days ago, or
    /// when its chat was not used for more than 30 days (a sub-agent's: 2). A
    /// short note stays in its place. Nothing goes while all chats together
    /// take less than 1 GiB.
    ///
    /// These stay: all messages and answers, every call with its arguments,
    /// steps marked as failed, pictures and files, outputs under 4 KB, and the
    /// last two turns of a chat of yours that was not used. Chats that work or
    /// wait for you are left alone.
    ///
    /// Only the output of functions that read or run a command goes. That
    /// includes a command that changed something (a push, a new issue), one
    /// that asked a model, and one that failed without saying so.
    ///
    /// It needs the cron, harness and approval-gate workers. Without one of them
    /// it does not start, or stops where it is.
    #[serde(default)]
    pub delete_old_tool_output: bool,
}

/// The entry the setting is in: the worker's own id (see
/// [`configuration::config_id`]) with a suffix, so that two instances do not
/// share one.
pub(crate) fn setting_id() -> String {
    format!("{}-cleanup", configuration::config_id())
}

/// Whether the setting is on, asked now. Whatever is not a clear yes is a no.
pub async fn is_on(others: &dyn Others) -> bool {
    match others.setting().await {
        Ok(value) => says_on(&value),
        Err(error) => {
            tracing::debug!(error = %error, "no clean-up setting could be read: it is off");
            false
        }
    }
}

fn says_on(value: &Value) -> bool {
    // A list would parse as the fields in order.
    value.is_object()
        && serde_json::from_value::<CleanupConfig>(value.clone())
            .is_ok_and(|config| config.delete_old_tool_output)
}

/// The workers a pass asks, over the worker's client.
pub struct Engine(pub Arc<IIIClient>);

#[async_trait]
impl Others for Engine {
    async fn setting(&self) -> Result<Value, String> {
        let entry = configuration::call_configuration_with_retry(
            &self.0,
            "configuration::get",
            json!({ "id": setting_id() }),
        )
        .await?;
        entry
            .get("value")
            .cloned()
            .ok_or_else(|| "configuration::get answered without a value".into())
    }

    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, String> {
        self.0
            .call(CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(CALL_TIMEOUT_MS),
            })
            .await
            .map_err(|e| e.to_string())
    }

    fn connected(&self) -> Connected {
        crate::trim_timer::connected(&self.0)
    }
}

/// Declare the setting, off unless something is stored for it. A failure is
/// never a reason not to start. It changes nothing that is stored: a `true`
/// from before still counts.
pub async fn register_setting(iii: &IIIClient) {
    let payload = json!({
        "id": setting_id(),
        "name": "Session Manager clean-up",
        "description": "Whether the output of old tool results is deleted.",
        "schema": schemars::schema_for!(CleanupConfig).schema,
        "metadata": { "ui_form": DEFAULT_SETTING_ID },
        "initial_value": CleanupConfig::default(),
    });
    if let Err(error) = configuration::ensure_configuration(iii, payload).await {
        tracing::warn!(
            error = %error,
            "the clean-up setting could not be declared; what is stored for it still counts"
        );
    }
}

/// The nightly observer, while there is one.
#[derive(Default)]
pub struct Nightly {
    observer: tokio::sync::Mutex<Option<ObserverHandle>>,
}

impl Nightly {
    /// Read the setting again, and add or remove the observer to match. A
    /// running pass reads the setting itself, before every chat.
    pub async fn follow_setting(&self, iii: &Arc<IIIClient>) {
        self.follow(iii, &Engine(iii.clone())).await;
    }

    async fn follow(&self, iii: &IIIClient, others: &dyn Others) {
        let mut observer = self.observer.lock().await;
        let on = is_on(others).await;
        if on && observer.is_none() {
            let handle = iii.observe(tick_source(), TICK_FN);
            handle.on_state_change(|state, reason| {
                if *state == ObserverState::Error {
                    tracing::warn!(reason = ?reason, "the nightly clean-up cannot be scheduled");
                }
            });
            *observer = Some(handle);
            tracing::info!(schedule = NIGHTLY, "old tool output is deleted each night");
        } else if !on && let Some(handle) = observer.take() {
            // The setting is off already, for whatever still arrives.
            let _ = handle.dispose().await;
            tracing::info!("old tool output is no longer deleted");
        }
    }

    /// Whether an invocation is a delivery to the nightly observer.
    async fn is_own_tick(&self, activation: Option<&Activation>) -> bool {
        let observer = self.observer.lock().await;
        match (activation, observer.as_ref()) {
            (Some(activation), Some(own)) => activation.observer_id == own.id(),
            _ => false,
        }
    }
}

fn tick_source() -> Source {
    Source::function(CRON_ON_TICK_FN)
        .args(json!({ "expression": NIGHTLY }))
        .capture([Capture::Output])
}

/// What the observer delivers. Nothing in it is read: a caller could send it
/// too.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct NightTick {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct NightTickResponse {
    /// Whether a pass was started: only for a delivery to the worker's own
    /// observer of `cron::on-tick`, never for a call.
    pub started: bool,
}

/// Register [`TICK_FN`].
pub fn register(iii: &Arc<IIIClient>, state: &AppState) {
    let state = state.clone();
    iii.register_function(
        TICK_FN,
        RegisterFunction::new_async(move |_tick: NightTick| {
            let state = state.clone();
            async move {
                let started = on_night(&state).await;
                Ok::<NightTickResponse, Error>(NightTickResponse { started })
            }
        })
        .description(
            "Internal: the target of the worker's own nightly observer of cron::on-tick, which \
             exists only while the clean-up of old tool output is switched on. A call does \
             nothing.",
        )
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
}

/// Start a pass if this invocation is the nightly tick. It runs on by itself,
/// since it can take hours.
async fn on_night(state: &AppState) -> bool {
    let activation = iii_sdk::current_invocation().and_then(|ctx| ctx.activation);
    if !state.nightly.is_own_tick(activation.as_ref()).await {
        return false;
    }
    let service = state.runtime.read().await.service.clone();
    let engine = Engine(state.ctx.iii.clone());
    tokio::spawn(async move {
        service
            .delete_old_tool_output(&engine, MIN_TRANSCRIPT_BYTES)
            .await;
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_yes_is_on() {
        assert!(says_on(&json!({ "delete_old_tool_output": true })));
        assert!(!CleanupConfig::default().delete_old_tool_output);
        for value in [
            json!({}),
            json!({ "delete_old_tool_output": false }),
            json!({ "delete_old_tool_output": "true" }),
            json!({ "delete_old_tool_output": 1 }),
            json!({ "delete_old_tool_output": null }),
            // A version with more to say may mean something else.
            json!({ "delete_old_tool_output": true, "a_later_key": 1 }),
            json!([true]),
            json!(true),
            Value::Null,
        ] {
            assert!(!says_on(&value), "{value}");
        }
    }

    /// What is stored for the setting.
    struct Stored(Result<Value, String>);

    #[async_trait]
    impl Others for Stored {
        async fn setting(&self) -> Result<Value, String> {
            self.0.clone()
        }

        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Value, String> {
            Err("not asked here".into())
        }
    }

    fn no_entry() -> Stored {
        Stored(Err("remote error (NOT_FOUND): no such entry".into()))
    }

    /// A client of an engine that is not there: it keeps its observers to
    /// itself.
    fn offline() -> IIIClient {
        iii_sdk::register_worker("ws://127.0.0.1:59631", iii_sdk::InitOptions::default())
    }

    #[tokio::test]
    async fn a_setting_that_cannot_be_read_is_off() {
        assert!(!is_on(&no_entry()).await);
    }

    #[tokio::test]
    async fn the_observer_is_there_while_the_setting_is_on() {
        let on = Stored(Ok(json!({ "delete_old_tool_output": true })));
        let off = Stored(Ok(json!({ "delete_old_tool_output": false })));
        let unclear = Stored(Ok(json!({ "delete_old_tool_output": "yes" })));
        let iii = offline();
        let nightly = Nightly::default();
        for not_on in [&off, &unclear, &no_entry()] {
            nightly.follow(&iii, not_on).await;
            assert!(nightly.observer.lock().await.is_none());

            nightly.follow(&iii, &on).await;
            let first = nightly.observer.lock().await.clone().expect("an observer");
            // Another change of the entry does not add a second one.
            nightly.follow(&iii, &on).await;
            let same = nightly.observer.lock().await.clone().expect("an observer");
            assert_eq!(same.id(), first.id());

            nightly.follow(&iii, not_on).await;
            assert!(nightly.observer.lock().await.is_none());
            assert_eq!(first.state(), ObserverState::Disposed);
        }
    }

    /// Prevents: an agent that calls the target by name, or observes something
    /// with it, starting a pass.
    #[tokio::test]
    async fn only_the_workers_own_observer_starts_a_pass() {
        let from = |observer_id: &str| Activation {
            observer_id: observer_id.to_string(),
            activation_id: Some("a_1".to_string()),
        };
        let nightly = Nightly::default();
        assert!(!nightly.is_own_tick(None).await);
        assert!(!nightly.is_own_tick(Some(&from("another"))).await);

        let own = offline().observe(tick_source(), TICK_FN);
        let tick = from(own.id());
        *nightly.observer.lock().await = Some(own);
        assert!(nightly.is_own_tick(Some(&tick)).await);
        assert!(!nightly.is_own_tick(Some(&from("another"))).await);
        assert!(!nightly.is_own_tick(None).await);

        nightly.observer.lock().await.take();
        assert!(!nightly.is_own_tick(Some(&tick)).await);
    }

    /// The text a person reads next to the switch.
    #[test]
    fn the_setting_says_what_it_does() {
        let schema = serde_json::to_value(schemars::schema_for!(CleanupConfig).schema).unwrap();
        let field = &schema["properties"]["delete_old_tool_output"];
        assert_eq!(field["default"], json!(false));
        let text = field["description"].as_str().expect("a description");
        for part in [
            "cannot be undone",
            "These stay",
            "changed something",
            "asked a model",
        ] {
            assert!(text.contains(part), "{part}");
        }
    }
}
