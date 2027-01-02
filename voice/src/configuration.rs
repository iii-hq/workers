//! Integration with the `configuration` worker: register the schema, fetch the
//! authoritative value at boot, and hot-reload it when it changes.
//!
//! `configuration` is a REQUIRED boot dependency: a failed register or fetch
//! aborts startup rather than running on a guessed model or endpoint.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{CallRequest, Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::config::WorkerConfig;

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
/// For each try to read. An engine that restarts loses the answer, and the
/// reloads after it wait for this one. A save has the SDK's longer time: one that
/// is only slow would be told as one that may have failed.
const READ_TIMEOUT_MS: u64 = 5_000;
const CONFIG_RETRIES: u32 = 3;
/// Base backoff between configuration RPC retries, multiplied by the attempt
/// number for a linear backoff.
const CONFIG_RETRY_BACKOFF_MS: u64 = 250;
/// How often settings are stored at most while somebody else changes the
/// dictionary at the same moment.
const STORE_TRIES: u32 = 5;
/// How often the connection is looked at. The SDK connects again by itself, 2 s
/// after it lost one at the earliest, and tells nobody that it did.
const LOOK: Duration = Duration::from_millis(500);
/// The same, after an engine that is back didn't take the schema.
const LOOK_LATER: Duration = Duration::from_secs(5);

/// Gets the settings each time they were read again.
pub type OnReload = Arc<dyn Fn(Arc<WorkerConfig>) + Send + Sync>;

/// Register the schema without replacing an existing value. The optional seed
/// or built-in default becomes `initial_value` only on the first registration.
pub async fn register_config(iii: &IIIClient, seed: Option<&WorkerConfig>) -> Result<(), String> {
    iii_console_ui::register_configuration_identity(iii, "voice", config_id());
    ensure_configuration(iii, registration(seed)).await
}

fn registration(seed: Option<&WorkerConfig>) -> Value {
    let mut payload = json!({
        "id": config_id(),
        "name": "Voice",
        "description": "Dictation, read aloud and limits.",
        "schema": WorkerConfig::json_schema(),
        "metadata": { "ui_form": CONFIG_ID },
    });
    // The candidate (seed, else the built-in default) is forwarded
    // unconditionally: `configuration::ensure` installs it atomically ONLY
    // against an absent/null entry, so a stored operator/Compose override is
    // preserved without a client-side read-then-register race.
    payload["initial_value"] = seed.cloned().unwrap_or_default().to_json();
    payload
}

/// Brings the schema again to an engine that comes back. One that has started
/// again still has the settings and not their schema, and until their worker
/// registers it refuses every change to them, by Voice's page or by a form.
/// They may have been edited in between, so they are read again too.
pub async fn register_at_each_return(
    iii: Arc<IIIClient>,
    seed: Option<WorkerConfig>,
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
        if let Err(error) = ensure_configuration(&iii, registration(seed.as_ref())).await {
            tracing::warn!(%error, "the engine is back and didn't take the schema of the settings");
            pause = LOOK_LATER;
            continue;
        }
        was_away = false;
        tracing::info!("the engine is back and has the schema of the settings");
        let (iii, cell, on_reload) = (iii.clone(), cell.clone(), on_reload.clone());
        // Not waited for: the engine may go away again meanwhile.
        tokio::spawn(async move {
            if let Some(cfg) = on_config_change(&iii, &cell).await {
                on_reload(cfg);
            }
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
        tracing::info!("no configuration value found; using built-in defaults");
        return Ok(WorkerConfig::default());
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

/// What sends a person's own words away, or lets them change a text: the
/// `dictionary`, and whether their names are listened for.
const NAME_SETTINGS: [&str; 3] = ["listen_for_names", "names_may_leave", "names_leave_out"];

type OwnWords = (Option<Value>, [Option<Value>; NAME_SETTINGS.len()]);

fn own_words(record: &Value) -> OwnWords {
    let names = NAME_SETTINGS.map(|field| record["stt"].get(field).cloned());
    (record.get("dictionary").cloned(), names)
}

/// Restore only these settings. A choice changes other fields of `stt`.
fn put_back(record: &mut Value, (dictionary, names): OwnWords) {
    let put = |record: Option<&mut Value>, field: &str, value: Option<Value>| {
        let Some(record) = record.and_then(Value::as_object_mut) else {
            return;
        };
        match value {
            Some(value) => record.insert(field.into(), value),
            None => record.remove(field),
        };
    };
    if names.iter().any(Option::is_some) && record["stt"].is_null() {
        record["stt"] = json!({});
    }
    for (field, value) in NAME_SETTINGS.into_iter().zip(names) {
        put(record.get_mut("stt"), field, value);
    }
    put(Some(record), "dictionary", dictionary);
}

/// Keep `value`, which has [`own_words`] as they were read. The engine replaces
/// the whole record, so what somebody turned off or changed since then would be
/// back. The engine says what it replaced: theirs is put in again. The errors do
/// not repeat `value`: an old setting may hold a key in clear.
pub async fn store(iii: &IIIClient, mut value: Value) -> Result<(), String> {
    const UNSURE: &str = "the settings of voice may be saved, with the dictionary and the names \
                          to listen for as they were before: look at them in the settings";
    let mut before = own_words(&value);
    for at in 0..STORE_TRIES {
        let reply = match set(iii, &value).await {
            Ok(reply) => reply,
            Err(NotSet::Refused) if at == 0 => {
                return Err("the settings of voice could not be saved".to_string());
            }
            Err(_) => return Err(UNSURE.to_string()),
        };
        let replaced = &reply["old_value"];
        let theirs = own_words(replaced);
        if !replaced.is_object() || !value.is_object() || theirs == before {
            return Ok(());
        }
        before = own_words(&value);
        put_back(&mut value, theirs);
    }
    Err(UNSURE.to_string())
}

enum NotSet {
    /// The engine said no, and stored nothing.
    Refused,
    /// Its answer is missing, or does not say: the value may be stored.
    Unknown,
}

/// Tries again only after a refusal. If just the answer was lost, the next one
/// would name this worker's own record as the one it replaced, and hide what
/// somebody else had changed.
async fn set(iii: &IIIClient, value: &Value) -> Result<Value, NotSet> {
    for attempt in 1..=CONFIG_RETRIES {
        let payload = json!({ "id": config_id(), "value": value });
        match call_configuration(iii, "configuration::set", payload).await {
            Ok(reply) => return Ok(reply),
            // An engine that keeps its settings on another one also says
            // ADAPTER_ERROR when they are stored there and can't be read back.
            Err(Error::Remote { code, .. }) if code != "ADAPTER_ERROR" => {
                tracing::warn!(attempt, code, "the engine did not take the settings");
            }
            Err(_) => {
                tracing::warn!("no answer to whether the settings are stored");
                return Err(NotSet::Unknown);
            }
        }
        if attempt < CONFIG_RETRIES {
            let pause = CONFIG_RETRY_BACKOFF_MS * u64::from(attempt);
            tokio::time::sleep(Duration::from_millis(pause)).await;
        }
    }
    Err(NotSet::Refused)
}

/// Read the live configuration and swap it in. Gives what it swapped in.
pub async fn reload(iii: &IIIClient, cell: &ConfigCell) -> Result<Arc<WorkerConfig>, String> {
    reload_with(cell, fetch_config(iii)).await
}

async fn reload_with(
    cell: &ConfigCell,
    fetch: impl Future<Output = Result<WorkerConfig, String>>,
) -> Result<Arc<WorkerConfig>, String> {
    // One deployment per Voice process. Serialize reads through publication
    // so a delayed read cannot restore a revoked dictionary. Readers still
    // have the previous snapshot while the engine answers.
    static RELOADING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = RELOADING.lock().await;
    match fetch.await {
        Ok(cfg) => apply_config(cell, cfg).await,
        Err(error) => {
            // What could not be read may have turned the dictionary or the names
            // off, so nobody's words are used until the settings are read again.
            let mut cfg = WorkerConfig::clone(&*cell.read().await);
            let had_names = std::mem::take(&mut cfg.stt.listen_for_names);
            if cfg.dictionary.take().is_some() || had_names {
                tracing::warn!(
                    "dictionary and names off until the settings of voice can be read again"
                );
                apply_config(cell, cfg).await;
            }
            return Err(error);
        }
    }
    Ok(cell.read().await.clone())
}

/// Swap the config snapshot under the write lock.
pub async fn apply_config(cell: &ConfigCell, mut cfg: WorkerConfig) {
    // A running session keeps the dictionary identity of its recognizer.
    // Give even a reload of the same worker name a fresh identity.
    cfg.dictionary = cfg.dictionary.as_deref().cloned().map(Arc::new);
    *cell.write().await = Arc::new(cfg);
}

/// Payload of the internal config-change handler: the `configuration::on-updated`
/// event, captured as output. The handler re-fetches the authoritative value,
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
        RegisterFunction::new_async(move |_event: OnConfigChangeEvent| {
            let cell = cell_for_fn.clone();
            let engine = engine.clone();
            let on_reload = on_reload.clone();
            async move {
                if let Some(cfg) = on_config_change(&engine, &cell).await {
                    on_reload(cfg);
                }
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
            .filters(config_update_filters(config_id()))
            .capture([Capture::Output]),
        CONFIG_FN_ID,
    )
}

/// Selects the `configuration:updated` events of one entry.
fn config_update_filters(id: &str) -> Value {
    json!({
        "input.id": { "$eq": id },
        "input.event_type": { "$eq": "configuration:updated" },
    })
}

/// Reload from the AUTHORITATIVE configuration. Returns the new snapshot when
/// one was applied.
///
/// The caller-supplied event payload is deliberately ignored:
/// `voice::on-config-change` is a bus function, so trusting a `new_value` in
/// the payload would let any caller repoint the transcription endpoint.
async fn on_config_change(iii: &IIIClient, cell: &ConfigCell) -> Option<Arc<WorkerConfig>> {
    let cfg = match reload(iii, cell).await {
        Ok(cfg) => cfg,
        Err(e) => {
            tracing::error!(
                error = %e,
                "config-change: failed to fetch authoritative configuration; keeping the previous one, without its dictionary and names"
            );
            return None;
        }
    };
    tracing::info!("voice configuration reloaded");
    Some(cfg)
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

async fn call_configuration(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, Error> {
    let request = CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: (function_id == "configuration::get").then_some(READ_TIMEOUT_MS),
    };
    iii.call(request.namespace("default")).await
}

async fn call_configuration_with_retry(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, String> {
    let mut last_err = String::new();
    for attempt in 1..=CONFIG_RETRIES {
        match call_configuration(iii, function_id, payload.clone()).await {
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
    fn config_observer_selects_updates_of_this_entry() {
        assert_eq!(
            config_update_filters("voice"),
            json!({
                "input.id": { "$eq": "voice" },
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

    #[test]
    fn what_somebody_left_is_put_back_and_nothing_else() {
        let ours = json!({ "stt": { "backend": "router", "listen_for_names": true, "names_may_leave": true, "names_leave_out": ["/sky"] }, "dictionary": { "worker": "words" } });
        let mut value = ours.clone();
        put_back(
            &mut value,
            own_words(&json!({ "stt": { "backend": "local" } })),
        );
        assert_eq!(value, json!({ "stt": { "backend": "router" } }));
        put_back(&mut value, own_words(&ours));
        assert_eq!(value, ours);
        let mut bare = json!({ "tts": {} });
        put_back(&mut bare, own_words(&json!({})));
        assert_eq!(bare, json!({ "tts": {} }));
        put_back(&mut bare, own_words(&ours));
        assert_eq!(own_words(&bare), own_words(&ours));
    }

    #[tokio::test]
    async fn a_delayed_read_cannot_restore_a_disabled_dictionary() {
        let cell: ConfigCell = Arc::default();
        let (release, wait) = tokio::sync::oneshot::channel();
        let old = reload_with(&cell, async {
            wait.await.unwrap();
            WorkerConfig::from_yaml("dictionary: { worker: words }")
        });
        let disable = reload_with(&cell, async { Ok(WorkerConfig::default()) });
        tokio::pin!(old, disable);
        assert!(futures::poll!(&mut old).is_pending());
        assert!(cell.try_read().is_ok());
        assert!(futures::poll!(&mut disable).is_pending());
        release.send(()).unwrap();
        assert!(old.await.unwrap().dictionary.is_some());
        assert!(disable.await.unwrap().dictionary.is_none());
        assert!(cell.read().await.dictionary.is_none());
    }

    #[tokio::test]
    async fn settings_that_cannot_be_read_turn_only_the_dictionary_and_the_names_off() {
        let cell: ConfigCell = Arc::default();
        let on = || {
            WorkerConfig::from_yaml(
                "{ max_sessions: 3, dictionary: { worker: words }, stt: { listen_for_names: true } }",
            )
        };
        reload_with(&cell, async { on() }).await.unwrap();
        let failed = reload_with(&cell, async { Err("no answer".to_string()) }).await;
        assert_eq!(failed.unwrap_err(), "no answer");
        assert!(cell.read().await.dictionary.is_none());
        assert!(!cell.read().await.stt.listen_for_names);
        assert_eq!(cell.read().await.max_sessions, 3);
        reload_with(&cell, async { on() }).await.unwrap();
        assert!(cell.read().await.dictionary.is_some());
        assert!(cell.read().await.stt.listen_for_names);
        // The names alone go off too.
        let names = WorkerConfig::from_yaml("stt: { listen_for_names: true }");
        reload_with(&cell, async { names }).await.unwrap();
        let failed = reload_with(&cell, async { Err("no answer".to_string()) }).await;
        assert!(failed.is_err() && !cell.read().await.stt.listen_for_names);
    }

    #[tokio::test]
    async fn apply_config_swaps_the_snapshot() {
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
        apply_config(
            &cell,
            WorkerConfig {
                max_sessions: 3,
                ..WorkerConfig::default()
            },
        )
        .await;
        assert_eq!(cell.read().await.max_sessions, 3);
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
