//! Integration with the `configuration` worker: register the schema, fetch the
//! authoritative value at boot, and hot-reload it when it changes.
//!
//! `configuration` is a REQUIRED boot dependency: a failed register or fetch
//! aborts startup rather than running on a guessed model or endpoint.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{
    CallRequest, Capture, IIIClient, Observed, ObserverHandle, RegisterFunction, Source,
};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::config::WorkerConfig;

mod speech;
mod speech_entry;
pub use speech::{read_speech, store_speech};

/// Hot-swappable config snapshot shared with every handler. A handler takes a
/// `read().await`, clones the inner `Arc` out, and drops the lock before doing
/// any work; `apply_config` replaces the inner `Arc` under the write lock.
pub type ConfigCell = Arc<RwLock<Arc<WorkerConfig>>>;

pub const CONFIG_ID: &str = "voice";

/// Process-stable entry identity; the form family remains CONFIG_ID.
pub fn config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| CONFIG_ID.to_string())
    })
    .as_str()
}
const CONFIG_FN_ID: &str = "voice::on-config-change";
/// The configuration worker's change event.
const ON_UPDATED_FN: &str = "configuration::on-updated";
const CONFIG_RETRIES: u32 = 3;
/// Base backoff between configuration RPC retries, multiplied by the attempt
/// number for a linear backoff.
const CONFIG_RETRY_BACKOFF_MS: u64 = 250;
/// How often the connection is looked at. The SDK connects again by itself, 2 s
/// after it lost one at the earliest, and tells nobody that it did.
const LOOK: Duration = Duration::from_millis(500);
/// The same, after an engine that is back didn't take the schema.
const LOOK_LATER: Duration = Duration::from_secs(5);

/// True when the deployment changed. The speech entry reloads independently.
pub type OnReload = Arc<dyn Fn(bool) + Send + Sync>;

/// Only an omitted file permits using built-in defaults as the initial value.
pub enum Seed {
    Initial(Box<WorkerConfig>),
    StoredOnly,
}

/// Register the schemas without replacing an existing value.
pub async fn register_config(iii: &IIIClient, seed: &Seed) -> Result<(), String> {
    iii_console_ui::register_configuration_identity(iii, "voice", config_id());
    register_entries(iii, seed).await
}

async fn register_entries(iii: &IIIClient, seed: &Seed) -> Result<(), String> {
    speech_entry::check_deployment(iii).await?;
    let initial = match seed {
        Seed::Initial(config) => Some(config.as_ref()),
        Seed::StoredOnly => {
            if stored(iii).await.unwrap_or_default().is_null() {
                return Err(
                    "Cannot load --config and no stored Voice deployment is available".into(),
                );
            }
            None
        }
    };
    ensure_configuration(iii, registration(initial)).await?;
    speech_entry::register_speech(iii, initial.map(|cfg| &cfg.speech)).await
}

fn registration(seed: Option<&WorkerConfig>) -> Value {
    let mut payload = json!({
        "id": config_id(),
        "name": "Voice",
        "description": "Dictation, read aloud and limits.",
        "schema": WorkerConfig::json_schema(),
        "metadata": { "ui_form": CONFIG_ID },
    });
    // Ensure installs the seed atomically only against an absent/null entry.
    // In stored-only mode never send one, even if storage changes mid-boot.
    if let Some(config) = seed {
        payload["initial_value"] = config.to_json();
    }
    payload
}

/// Brings the schema again to an engine that comes back. One that has started
/// again still has the settings and not their schema, and until their worker
/// registers it refuses every change to them, by Voice's page or by a form.
/// They may have been edited in between, so they are read again too.
pub async fn register_at_each_return(
    iii: Arc<IIIClient>,
    seed: Seed,
    cell: ConfigCell,
    on_reload: OnReload,
) {
    let (mut was_away, mut pause) = (false, LOOK);
    loop {
        tokio::time::sleep(std::mem::replace(&mut pause, LOOK)).await;
        let is_there = iii.get_connection_state() == IIIConnectionState::Connected;
        was_away |= !is_there;
        if !was_away || !is_there {
            continue;
        }
        if let Err(error) = register_entries(&iii, &seed).await {
            tracing::warn!(%error, "the engine is back and didn't take the schema of the settings");
            pause = LOOK_LATER;
            continue;
        }
        was_away = false;
        tracing::info!("the engine is back and has the schema of the settings");
        let (iii, cell, on_reload) = (iii.clone(), cell.clone(), on_reload.clone());
        // Not waited for: the engine may go away again meanwhile.
        tokio::spawn(async move {
            on_reload(on_config_change(&iii, &cell).await);
        });
    }
}

#[path = "../../crates/config-client/src/initialization.rs"]
mod initialization;

/// Initialize atomically when supported, otherwise use the warned legacy path.
async fn ensure_configuration(iii: &IIIClient, payload: serde_json::Value) -> Result<(), String> {
    initialization::ensure_with(payload, |function, payload| {
        call_configuration_with_retry(iii, function, payload)
    })
    .await
}

/// Read the live configuration (env-expanded by the configuration worker;
/// `from_json` does NOT re-expand).
pub async fn fetch_config(iii: &IIIClient) -> Result<WorkerConfig, String> {
    let value = get_config_value(iii).await?;
    if value.is_null() {
        return Err("Voice deployment is empty after registration".into());
    }
    let mut cfg = WorkerConfig::from_json(&value)?;
    // Who summarizes is shown to whoever asks for the choices, and what it is
    // asked goes to a model: neither may hold a variable of the engine. Voice
    // never saves one there, and somebody else may have.
    let summary = &mut cfg.tts.summary;
    if !summary.model.is_empty() || !summary.instructions.is_empty() {
        // As they are written, and not only looked at there: the settings may
        // have changed since they were read above.
        summary.as_written(&stored(iii).await?, "${");
    }
    Ok(cfg)
}

/// Require the assigned Voice entry and propagate missing or unreachable configuration.
async fn get_config_value(iii: &IIIClient) -> Result<Value, String> {
    try_get_config_value(iii)
        .await?
        .ok_or_else(|| format!("configuration `{}` not found", config_id()))
}

/// `Ok(None)` only for a missing entry, never a missing service.
async fn try_get_config_value(iii: &IIIClient) -> Result<Option<Value>, String> {
    match call_configuration_with_retry(iii, "configuration::get", json!({ "id": config_id() }))
        .await
    {
        Ok(resp) => Ok(resp.get("value").cloned()),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The settings as they are written: a `${NAME}` stays one.
pub async fn stored(iii: &IIIClient) -> Result<Value, String> {
    let payload = json!({ "id": config_id(), "raw": true });
    call_configuration_with_retry(iii, "configuration::get", payload)
        .await
        .map(|mut reply| reply["value"].take())
        .map_err(|_| "the settings of voice could not be read".to_string())
}

/// Keep `value` whole. The error does not repeat it: an old setting may hold a
/// key in clear.
pub async fn store(iii: &IIIClient, value: Value) -> Result<(), String> {
    let payload = json!({ "id": config_id(), "value": value });
    call_configuration_with_retry(iii, "configuration::set", payload)
        .await
        .map(|_| ())
        .map_err(|_| "the settings of voice could not be saved".to_string())
}

/// A deployment reload must not restore an old speech snapshot. Both
/// paths take the snapshot lock only for their own part of the update.
pub async fn apply_config(cell: &ConfigCell, mut cfg: WorkerConfig) {
    let mut current = cell.write().await;
    cfg.tts_revision = current
        .tts_revision
        .wrapping_add(u64::from(cfg.tts != current.tts));
    cfg.speech = current.speech.clone();
    *current = Arc::new(cfg);
}

/// Payload of the internal config-change handler: the `configuration::on-updated`
/// event, captured as input. The handler re-fetches the authoritative value,
/// so it reads only the advisory id.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct OnConfigChangeEvent {
    /// Configuration id that changed (advisory; the handler re-fetches).
    #[serde(default)]
    pub id: Option<String>,
}

/// Ack returned by the internal config-change handler.
#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
pub struct OnConfigChangeResponse {
    pub ok: bool,
}

/// Register the internal config-change handler and observe
/// `configuration::on-updated` for this worker's entry with it. The handler
/// re-fetches via `configuration::get` and ignores the event payload, so a
/// direct call can never inject config. The observer stays `pending` while
/// the configuration worker is absent; dropping the handle does not dispose it.
pub fn observe_config_changes(
    iii: &IIIClient,
    cell: ConfigCell,
    on_reload: OnReload,
) -> ObserverHandle {
    let cell_for_fn = cell.clone();
    let engine = iii.clone();
    iii.register_function(
        CONFIG_FN_ID,
        RegisterFunction::new_async(move |event: Observed<OnConfigChangeEvent>| {
            let cell = cell_for_fn.clone();
            let engine = engine.clone();
            let on_reload = on_reload.clone();
            async move {
                // The id is only a hint about which entry to read. Never
                // apply values from the event. A speech-only change must
                // leave the deployment and its recognizers alone.
                let deployment_changed = reload_deployment(&event, speech_entry::speech_id())
                    && on_config_change(&engine, &cell).await;
                on_reload(deployment_changed);
                Ok::<OnConfigChangeResponse, Error>(OnConfigChangeResponse { ok: true })
            }
        })
        .description(
            "Internal: hot-reload the voice worker from the authoritative configuration when \
             it changes, swapping the per-call snapshot.",
        )
        .metadata(json!({ "title": "Read the voice settings again" })),
    );

    iii.observe(
        Source::function(ON_UPDATED_FN)
            .filters(config_update_filters(
                config_id(),
                speech_entry::speech_id(),
            ))
            .capture([Capture::Input]),
        CONFIG_FN_ID,
    )
}

/// Both entries reload through the same handler.
fn config_update_filters(id: &str, speech_id: &str) -> Value {
    json!({
        "input.id": { "$in": [id, speech_id] },
        "input.event_type": { "$eq": "configuration:updated" },
    })
}

fn reload_deployment(event: &Observed<OnConfigChangeEvent>, speech_id: &str) -> bool {
    event.input.as_ref().and_then(|change| change.id.as_deref()) != Some(speech_id)
}

/// Reload from the AUTHORITATIVE configuration. Returns true on success.
///
/// The caller-supplied event payload is deliberately ignored:
/// `voice::on-config-change` is a bus function, so trusting a `new_value` in
/// the payload would let any caller repoint the transcription endpoint.
async fn on_config_change(iii: &IIIClient, cell: &ConfigCell) -> bool {
    let cfg = match fetch_config(iii).await {
        Ok(cfg) => cfg,
        Err(e) => {
            tracing::error!(
                error = %e,
                "config-change: failed to fetch authoritative configuration; keeping previous config"
            );
            return false;
        }
    };
    apply_config(cell, cfg).await;
    tracing::info!("voice configuration reloaded");
    true
}

/// `true` for the one error that is an answer rather than a failure: the entry
/// does not exist yet.
fn is_not_found(error: &str) -> bool {
    // Anchor on the SDK's own rendering instead of scanning the whole string:
    // a remote failure prints as `remote error ({code}): {message}`, and this
    // worker wraps a retried get as
    // `configuration::get failed after CONFIG_RETRIES attempts: {err}`. Peel
    // exactly that one wrapper (never a foreign one or a different attempt
    // count) and then require the NOT_FOUND envelope at the very start, so a
    // NOT_FOUND code buried in an unrelated message, a nested envelope, or a
    // different wrapper stays a real failure and propagates.
    const RETRY_WRAPPER: &str = "configuration::get failed after 3 attempts: ";
    const _: () = assert!(CONFIG_RETRIES == 3);
    let raw = error.trim();
    let raw = raw.strip_prefix(RETRY_WRAPPER).unwrap_or(raw);
    raw == "NOT_FOUND"
        || raw == "remote error (NOT_FOUND):"
        || raw.starts_with("remote error (NOT_FOUND): ")
}

async fn call_configuration_with_retry(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, String> {
    let mut last_err = String::new();
    for attempt in 1..=CONFIG_RETRIES {
        match iii
            .call(
                CallRequest {
                    function_id: function_id.to_string(),
                    payload: payload.clone(),
                    action: None,
                    timeout_ms: None,
                }
                .namespace("default"),
            )
            .await
        {
            Ok(v) => return Ok(v),
            Err(e) => {
                last_err = e.to_string();
                if matches!(&e, iii_sdk::errors::Error::Remote { code, .. } if code == "function_not_found" || code == "NOT_FOUND")
                {
                    return Err(last_err);
                }
                if is_not_found(&last_err) {
                    return Err(last_err);
                }
                if attempt < CONFIG_RETRIES {
                    tracing::warn!(
                        function_id,
                        attempt,
                        error = %last_err,
                        "configuration RPC failed; retrying"
                    );
                    tokio::time::sleep(Duration::from_millis(
                        CONFIG_RETRY_BACKOFF_MS * u64::from(attempt),
                    ))
                    .await;
                }
            }
        }
    }
    Err(format!(
        "{function_id} failed after {CONFIG_RETRIES} attempts: {last_err}"
    ))
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/config-client/tests/support/is_not_found_cases.rs"
    ));

    /// The missing-entry classifier only seeds on the configuration worker's
    /// standalone `NOT_FOUND` envelope; every unrelated failure or compound
    /// code propagates instead of clobbering a stored value with a default.
    #[test]
    fn is_not_found_matches_only_the_envelope_code() {
        assert_missing_entry_contract(super::is_not_found);
    }

    use super::*;

    #[test]
    fn a_speech_change_skips_deployment_and_recognizer_reload() {
        let reload = |input: Value| {
            let activation = serde_json::from_value(json!({
                "observer_id": "obs-1",
                "activation_id": "act-1",
                "function_id": ON_UPDATED_FN,
                "invocation_id": "inv-1",
                "status": "success",
                "started_at_ms": 1,
                "duration_ms": 0.5,
                "input": input,
            }))
            .unwrap();
            reload_deployment(&activation, "speech-id")
        };
        assert!(!reload(
            json!({"id": "speech-id", "event_type": "configuration:updated"})
        ));
        assert!(reload(
            json!({"id": "voice", "event_type": "configuration:updated"})
        ));
        assert!(reload(Value::Null));
    }

    #[test]
    fn config_observer_selects_updates_of_this_entry() {
        assert_eq!(
            config_update_filters("voice", "voice-speech"),
            json!({
                "input.id": { "$in": ["voice","voice-speech"] },
                "input.event_type": { "$eq": "configuration:updated" },
            })
        );
    }

    /// Only the entry's missing code short-circuits retries, never compound or message-only matches.
    #[test]
    fn a_missing_entry_is_not_retried() {
        assert!(is_not_found(
            "remote error (NOT_FOUND): configuration 'voice' not found"
        ));
        assert!(!is_not_found("connection reset by peer"));
        assert!(!is_not_found("RESOURCE_NOT_FOUND"));
        assert!(!is_not_found("remote error (ADAPTER_ERROR): NOT_FOUND"));
        assert!(!is_not_found(
            "remote error (OTHER): remote error (NOT_FOUND): nested"
        ));
    }

    #[tokio::test]
    async fn apply_config_swaps_the_snapshot() {
        let mut initial = WorkerConfig::default();
        initial.speech.version = 5;
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(initial)));
        apply_config(
            &cell,
            WorkerConfig {
                max_sessions: 3,
                ..WorkerConfig::default()
            },
        )
        .await;
        assert_eq!(cell.read().await.max_sessions, 3);
        assert_eq!(cell.read().await.speech.version, 5);
        assert_eq!(cell.read().await.tts_revision, 0);
        let mut changed = WorkerConfig::default();
        changed.tts.router.model = "replacement".into();
        apply_config(&cell, changed.clone()).await;
        apply_config(&cell, changed).await;
        assert_eq!(cell.read().await.tts_revision, 1);
        assert!(cell.read().await.to_json().get("tts_revision").is_none());
    }

    /// The config-change handler must stay off the public catalog.
    #[test]
    fn the_reload_handler_is_not_on_the_public_catalog() {
        let ids: Vec<&str> = crate::functions::catalog()
            .iter()
            .map(|s| s.function_id)
            .collect();
        assert!(!ids.contains(&CONFIG_FN_ID));
    }
}
