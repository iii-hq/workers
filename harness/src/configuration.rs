//! Integration with the `configuration` worker — register the schema, fetch
//! the authoritative value at boot, and hot-reload it when it changes. Tier 1
//! (ConfigCell + targeted re-observe), mirroring `context-manager` /
//! `approval-gate`.
//!
//! Every field hot-reloads — nothing requires a restart:
//!
//! - `sweep_expression` is the one STRUCTURAL field (the `cron::on-tick`
//!   observer that drives the pending-call sweep). On a change the handler
//!   observes the new expression, then disposes the old observer — a
//!   fail-safe overlap; the sweep is idempotent — keeping the
//!   [`Kept`] observer in [`LifecycleObservers`].
//! - Every OTHER field is a per-call tuning knob read from the live snapshot
//!   via [`Deps::cfg`](crate::deps::Deps::cfg); a change swaps the snapshot.
//!
//! `configuration` is a required boot dependency: a failed register/fetch
//! aborts startup.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use iii_sdk::{Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::config::{CHAT_ENTRY_KEYS, ChatEntry, WorkerConfig};
use crate::functions::sweep_pending::SWEEP_PENDING_ID;
use crate::observers::Kept;
use crate::subscriptions::{ON_SESSION_DELETED_ID, ON_SESSION_SETTLED_ID};

/// Hot-swappable config snapshot shared with every handler.
pub type ConfigCell = Arc<RwLock<Arc<WorkerConfig>>>;

pub const DEFAULT_CONFIG_ID: &str = "harness";

/// The configuration entry this worker owns.
///
/// `III_CONFIG_NAME` when a supervisor set it, else the built-in name. A worker
/// that hardcodes its id turns that id into a global scarce name: two instances
/// share one entry and take turns overwriting it, and each write reaches both.
/// Being told which entry is its own is what lets them differ.
pub fn config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_CONFIG_ID.to_string())
    })
    .as_str()
}
/// The harness's chat entry, `<id>-chat` ([`ChatEntry`]): the settings a
/// harness older than 1.15 would refuse in [`config_id`]'s entry.
pub fn chat_config_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| format!("{}-chat", config_id())).as_str()
}
const CONFIG_FN_ID: &str = "harness::on-config-change";
const CONFIG_TIMEOUT_MS: u64 = 5_000;
const CONFIG_RETRIES: u32 = 3;
const CONFIG_RETRY_BACKOFF_MS: u64 = 250;

/// Register the schema. The optional seed or built-in default is installed
/// only when no stored value exists; live configuration always takes precedence.
pub async fn register_config(iii: &IIIClient, seed: Option<&WorkerConfig>) -> Result<(), String> {
    discard_legacy_harness_config_if_needed(iii).await?;
    register_chat_entry(iii, seed).await?;
    move_chat_keys_out_of_the_harness_entry(iii).await?;
    migrate_stored_harness_config_if_needed(iii).await?;

    let mut payload = json!({
        "id": config_id(),
        "name": "Harness",
        "description": "How agent turns run and retry.",
        "schema": WorkerConfig::json_schema(),
        "metadata": { "ui_form": DEFAULT_CONFIG_ID },
    });
    // The candidate (seed, else the built-in default) is forwarded
    // unconditionally: `configuration::ensure` installs it atomically ONLY
    // against an absent/null entry, so a stored operator/Compose override is
    // preserved without a client-side read-then-register race.
    payload["initial_value"] = seed
        .map(|value| value.to_json())
        .unwrap_or_else(|| WorkerConfig::default().to_json());
    ensure_configuration(iii, payload).await
}

/// Register the chat entry's schema; the seed's (or the default) chat
/// settings are installed only when nothing is stored.
async fn register_chat_entry(iii: &IIIClient, seed: Option<&WorkerConfig>) -> Result<(), String> {
    let initial = seed.map(ChatEntry::of).unwrap_or_default();
    ensure_configuration(
        iii,
        json!({
            "id": chat_config_id(),
            "name": "Harness chat",
            "description": "Defaults for new chats and agent handoffs.",
            "schema": ChatEntry::json_schema(),
            "initial_value": initial.to_json(),
        }),
    )
    .await
}

/// A pre-release build kept `default_model` and `folder_preload` in its own
/// entry, where a harness older than 1.15 refuses them: copy them into the
/// chat entry (the harness entry's value wins: it is the one written last),
/// before [`migrate_stored_config`] drops them from the harness entry.
async fn move_chat_keys_out_of_the_harness_entry(iii: &IIIClient) -> Result<(), String> {
    let Some(stored) = try_get_value(iii, config_id(), true).await? else {
        return Ok(());
    };
    let moved = chat_keys(&stored);
    if moved.is_empty() {
        return Ok(());
    }
    let chat = try_get_value(iii, chat_config_id(), true)
        .await?
        .unwrap_or(Value::Null);
    let mut merged = chat.as_object().cloned().unwrap_or_default();
    merged.extend(moved);
    tracing::info!(
        from = config_id(),
        to = chat_config_id(),
        "moving the chat settings out of the harness configuration entry"
    );
    call_configuration_with_retry(
        iii,
        "configuration::set",
        json!({ "id": chat_config_id(), "value": Value::Object(merged) }),
    )
    .await
    .map(|_| ())
}

/// The chat entry's keys held by a stored harness entry.
fn chat_keys(stored: &Value) -> serde_json::Map<String, Value> {
    CHAT_ENTRY_KEYS
        .iter()
        .filter_map(|key| Some(((*key).to_string(), stored.get(*key)?.clone())))
        .filter(|(_, value)| !value.is_null())
        .collect()
}

#[path = "../../crates/config-client/src/initialization.rs"]
mod initialization;

/// Initialization only; intentional configuration migrations remain unchanged.
async fn ensure_configuration(iii: &IIIClient, payload: serde_json::Value) -> Result<(), String> {
    initialization::ensure_with(payload, |function, payload| {
        call_configuration_with_retry(iii, function, payload)
    })
    .await
}
/// Read the live `harness` configuration (env-expanded by the configuration
/// worker — `from_json` does NOT re-expand), with the chat entry's settings
/// filled in ([`ChatEntry`]; its defaults when it is missing).
pub async fn fetch_config(iii: &IIIClient) -> Result<WorkerConfig, String> {
    let value = get_config_value(iii).await?;
    let mut cfg = if value.is_null() {
        tracing::info!("no configuration value found; using built-in default configuration");
        WorkerConfig::default()
    } else {
        WorkerConfig::from_json(&value)?
    };
    let chat = try_get_value(iii, chat_config_id(), false)
        .await?
        .unwrap_or(Value::Null);
    ChatEntry::from_stored(&chat).apply(&mut cfg);
    Ok(cfg)
}

/// `true` for the one error that is a definitive answer rather than a
/// failure: the configuration worker's uppercase `NOT_FOUND` entry code.
/// Matched case-SENSITIVELY — the engine's missing-function code is the
/// lowercase `function_not_found` and a backend lookup failure is
/// `statement_not_found`; those must propagate as errors instead of being
/// read as "nothing stored yet", which would seed a default over a stored
/// operator/override value.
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

async fn get_config_value(iii: &IIIClient) -> Result<Value, String> {
    try_get_config_value(iii, false).await?.ok_or_else(|| {
        format!(
            "configuration `{config_entry}` not found",
            config_entry = config_id()
        )
    })
}

/// Returns `Ok(None)` when the entry does not exist (codes vary in case).
async fn try_get_config_value(iii: &IIIClient, raw: bool) -> Result<Option<Value>, String> {
    try_get_value(iii, config_id(), raw).await
}

/// [`try_get_config_value`] for any of this worker's entries.
async fn try_get_value(iii: &IIIClient, id: &str, raw: bool) -> Result<Option<Value>, String> {
    match call_configuration_with_retry(
        iii,
        "configuration::get",
        configuration_get_payload(id, raw),
    )
    .await
    {
        Ok(resp) => Ok(resp.get("value").cloned()),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The stored `harness` entry as written (raw: `${VAR}` placeholders kept),
/// `null` when nothing is stored yet. For server-side merges
/// (`harness::chat-settings::set`).
pub(crate) async fn read_stored(iii: &IIIClient) -> Result<Value, String> {
    Ok(try_get_config_value(iii, true)
        .await?
        .unwrap_or(Value::Null))
}

/// Replace the stored `harness` entry; the configuration worker validates it
/// against the registered schema and calls `configuration::on-updated`.
pub(crate) async fn write_stored(iii: &IIIClient, value: Value) -> Result<(), String> {
    call_configuration_with_retry(
        iii,
        "configuration::set",
        json!({ "id": config_id(), "value": value }),
    )
    .await
    .map(|_| ())
}

fn configuration_get_payload(id: &str, raw: bool) -> Value {
    json!({ "id": id, "raw": raw })
}

/// The stored chat entry as written, `null` when nothing is stored yet.
pub(crate) async fn read_stored_chat(iii: &IIIClient) -> Result<Value, String> {
    Ok(try_get_value(iii, chat_config_id(), true)
        .await?
        .unwrap_or(Value::Null))
}

/// Replace the stored chat entry (`configuration::on-updated` follows).
pub(crate) async fn write_stored_chat(iii: &IIIClient, value: Value) -> Result<(), String> {
    call_configuration_with_retry(
        iii,
        "configuration::set",
        json!({ "id": chat_config_id(), "value": value }),
    )
    .await
    .map(|_| ())
}

/// True when the stored value matches the pre-Rust harness entry (permissions
/// block and/or stale provider credentials).
fn is_legacy_harness_value(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    obj.contains_key("permissions") || obj.contains_key("providers")
}

/// Legacy keys present in a stored value (for the discard warning).
fn legacy_harness_keys(value: &Value) -> Vec<&'static str> {
    let Some(obj) = value.as_object() else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    if obj.contains_key("permissions") {
        keys.push("permissions");
    }
    if obj.contains_key("providers") {
        keys.push("providers");
    }
    keys
}

/// Discard a pre-Rust harness configuration entry so strict schema registration
/// can succeed. There is no `configuration::delete`; unlock a permissive schema,
/// replace the value with built-in defaults, then let the caller register the
/// real schema.
async fn discard_legacy_harness_config_if_needed(iii: &IIIClient) -> Result<(), String> {
    // The current schema may already be registered after a failed upgrade.
    // Inspect raw data so validation cannot block the migrations below.
    let Some(value) = try_get_config_value(iii, true).await? else {
        return Ok(());
    };
    if value.is_null() || !is_legacy_harness_value(&value) {
        return Ok(());
    }

    let dropped = legacy_harness_keys(&value);
    tracing::warn!(
        dropped_keys = ?dropped,
        "legacy pre-Rust harness configuration detected; discarding stored value and \
         re-seeding with built-in turn-loop defaults — provider credentials belong in the \
         llm-router entry, approval defaults belong in the approval-gate entry"
    );

    call_configuration_with_retry(
        iii,
        "configuration::register",
        json!({
            "id": config_id(),
            "name": "Harness",
            "description": "Legacy harness configuration placeholder (discarding pre-Rust entry).",
            "schema": {
                "type": "object",
                "additionalProperties": true
            },
        }),
    )
    .await?;

    call_configuration_with_retry(
        iii,
        "configuration::set",
        json!({
            "id": config_id(),
            "value": WorkerConfig::default().to_json(),
        }),
    )
    .await?;

    Ok(())
}

/// Migrate stored settings before re-registering the strict schema. Raw reads
/// keep placeholders intact and let an entry rejected by the current schema
/// recover: Serde's `agent_trigger` alias is not accepted by that schema.
async fn migrate_stored_harness_config_if_needed(iii: &IIIClient) -> Result<(), String> {
    let Some(value) = try_get_config_value(iii, true).await? else {
        return Ok(());
    };
    let mut migrated = value.clone();
    if !migrate_stored_config(&mut migrated) {
        return Ok(());
    }

    tracing::info!("migrating stored harness configuration to the current schema");
    call_configuration_with_retry(
        iii,
        "configuration::register",
        json!({
            "id": config_id(),
            "name": "Harness",
            "description": "Harness configuration migration.",
            "schema": {
                "type": "object",
                "additionalProperties": true
            },
        }),
    )
    .await?;

    let mut expected = value;
    loop {
        let response = call_configuration_with_retry(
            iii,
            "configuration::set",
            json!({ "id": config_id(), "value": migrated }),
        )
        .await?;
        let overwritten = response.get("old_value").cloned().ok_or_else(|| {
            "configuration::set response missing old_value during harness migration".to_string()
        })?;
        let Some(rebased) = reconcile_migration_write(&mut expected, &migrated, overwritten) else {
            return Ok(());
        };
        tracing::warn!(
            "harness configuration changed during migration; preserving the intervening update"
        );
        migrated = rebased;
    }
}

fn migrate_stored_config(value: &mut Value) -> bool {
    let Some(settings) = value.as_object_mut() else {
        return false;
    };
    let mut changed = settings.remove("provider_identity_prompt").is_some();
    // They live in the chat entry (copied there first): a harness older
    // than 1.15 does not boot on an entry that holds them.
    for key in CHAT_ENTRY_KEYS {
        changed |= settings.remove(key).is_some();
    }
    if let Some(expose) = settings
        .get_mut("default_functions")
        .and_then(|policy| policy.get_mut("expose"))
        && expose.as_str() == Some("agent_trigger")
    {
        *expose = json!("agent_call");
        changed = true;
    }
    // Every install seeded the old default into the store; left there it
    // would cut router::chat before the router's longer stream budget.
    // shortcut: a stored value of exactly 620000 cannot be kept (it is rewritten on every boot); drop this once no store predates the longer default.
    if settings.get("router_timeout_ms").and_then(Value::as_u64) == Some(620_000) {
        settings.insert(
            "router_timeout_ms".into(),
            json!(WorkerConfig::default().router_timeout_ms),
        );
        changed = true;
    }
    changed
}

fn reconcile_migration_write(
    expected: &mut Value,
    written: &Value,
    mut overwritten: Value,
) -> Option<Value> {
    // `old_value` is atomic with the set. A mismatch means this write replaced
    // a newer snapshot, so restore that snapshot with only its migrations applied.
    if overwritten == *expected {
        return None;
    }
    *expected = written.clone();
    migrate_stored_config(&mut overwritten);
    Some(overwritten)
}

/// Swap the config snapshot under the write lock.
pub async fn apply_config(cell: &ConfigCell, cfg: WorkerConfig) {
    *cell.write().await = Arc::new(cfg);
}

/// The cron worker's tick source; its args are `{ expression }`.
const ON_TICK_FN: &str = "cron::on-tick";
/// session-manager's deletion event.
const ON_SESSION_DELETED_FN: &str = "session::on-deleted";
/// session-manager's word that a conversation was settled or opened.
pub(crate) const ON_SETTLED_CHANGED_FN: &str = "session::on-settled-changed";
/// The engine's configuration change event.
const ON_CONFIGURATION_UPDATED_FN: &str = "configuration::on-updated";

/// Live observers retained for the worker lifetime.
pub struct LifecycleObservers {
    pub sweep: std::sync::Mutex<Kept>,
    _session_deleted: Kept,
    _session_settled: Kept,
}

impl LifecycleObservers {
    pub fn new(sweep: Kept, session_deleted: Kept, session_settled: Kept) -> Self {
        Self {
            sweep: std::sync::Mutex::new(sweep),
            _session_deleted: session_deleted,
            _session_settled: session_settled,
        }
    }
}

/// Observe `cron::on-tick` for the current `sweep_expression`. The observer
/// stays `pending` while the cron worker is away, and a bad expression ends
/// it in `error` (`INVALID_CRON_EXPRESSION`), which is logged.
pub fn observe_sweep(iii: &IIIClient, cfg: &WorkerConfig) -> Kept {
    let (iii, expression) = (iii.clone(), cfg.sweep_expression.clone());
    crate::observers::keep(move || {
        let handle = iii.observe(
            Source::function(ON_TICK_FN)
                .args(json!({ "expression": expression }))
                .capture([Capture::Output]),
            SWEEP_PENDING_ID,
        );
        log_failure(&handle, ON_TICK_FN);
        handle
    })
}

pub fn observe_session_deleted(iii: &IIIClient) -> Kept {
    let iii = iii.clone();
    crate::observers::keep(move || {
        let handle = iii.observe(
            Source::function(ON_SESSION_DELETED_FN).capture([Capture::Output]),
            ON_SESSION_DELETED_ID,
        );
        log_failure(&handle, ON_SESSION_DELETED_FN);
        handle
    })
}

/// Pending for as long as session-manager is one that settles nothing.
pub fn observe_session_settled(iii: &IIIClient) -> Kept {
    let iii = iii.clone();
    crate::observers::keep(move || {
        let handle = iii.observe(
            Source::function(ON_SETTLED_CHANGED_FN).capture([Capture::Output]),
            ON_SESSION_SETTLED_ID,
        );
        log_failure(&handle, ON_SETTLED_CHANGED_FN);
        handle
    })
}

/// Warn once if the observer ends in `error` or is disposed; a `pending` one
/// waits quietly for its source.
fn log_failure(handle: &ObserverHandle, source: &'static str) {
    let handle = handle.clone();
    tokio::spawn(async move {
        if let Err(error) = handle.ready().await {
            tracing::warn!(source, observer = %handle.id(), %error, "lifecycle observer failed");
        }
    });
}

/// Keep the freshly created observer, then dispose the old one
/// (observe-new-then-dispose-old: a fail-safe overlap).
fn replace_slot(slot: &std::sync::Mutex<Kept>, new: Kept) {
    let old = std::mem::replace(&mut *slot.lock().unwrap_or_else(|p| p.into_inner()), new);
    tokio::spawn(async move {
        if let Err(error) = old.dispose().await {
            tracing::warn!(%error, "disposing the previous sweep observer failed");
        }
    });
}

/// Internal `harness::on-config-change` payload: the `configuration::on-updated`
/// event, delivered as the output. The handler re-fetches the authoritative
/// configuration, so it reads only the (advisory) configuration id; a struct
/// keeps the request schema concrete.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct OnConfigChangeEvent {
    /// Configuration id that changed (advisory; the handler re-fetches).
    #[serde(default)]
    pub id: Option<String>,
}

/// Ack returned by the internal `harness::on-config-change` handler.
#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
pub struct OnConfigChangeResponse {
    pub ok: bool,
}

/// Register the internal config-change handler and observe
/// `configuration::on-updated` for this worker's entry with it. `handles`
/// holds the live sweep observer the handler replaces when
/// `sweep_expression` changes.
pub fn observe_config_changes(
    iii: &Arc<IIIClient>,
    cell: ConfigCell,
    handles: Arc<LifecycleObservers>,
    functions: crate::discovery::FunctionsCell,
) -> Kept {
    let cell_for_fn = cell.clone();
    let handles_for_fn = handles.clone();
    let engine = iii.clone();
    iii.register_function(
        CONFIG_FN_ID,
        RegisterFunction::new_async(move |_event: OnConfigChangeEvent| {
            let cell = cell_for_fn.clone();
            let handles = handles_for_fn.clone();
            let engine = engine.clone();
            let functions = functions.clone();
            async move {
                on_config_change(&engine, &cell, &handles, &functions).await;
                Ok::<OnConfigChangeResponse, Error>(OnConfigChangeResponse { ok: true })
            }
        })
        .description(
            "Internal: hot-reload harness from the authoritative configuration when it changes — \
             replaces the cron pending-sweep observer on a sweep_expression change and swaps the \
             per-call tuning snapshot otherwise.",
        )
        .metadata(json!({ "internal": true })),
    );

    let iii = iii.clone();
    crate::observers::keep(move || {
        iii.observe(
            Source::function(ON_CONFIGURATION_UPDATED_FN)
                .filters(config_change_filters(config_id(), chat_config_id()))
                .capture([Capture::Output]),
            CONFIG_FN_ID,
        )
    })
}

/// The calls of `configuration::on-updated` this worker reloads on: updates
/// of its own entry and of its chat entry.
fn config_change_filters(id: &str, chat_id: &str) -> Value {
    json!({
        "input.id": { "$in": [id, chat_id] },
        "input.event_type": { "$eq": "configuration:updated" },
    })
}

/// Reload from the AUTHORITATIVE configuration. The delivered event is
/// intentionally ignored: a direct call can never inject config.
async fn on_config_change(
    iii: &IIIClient,
    cell: &ConfigCell,
    handles: &LifecycleObservers,
    functions: &crate::discovery::FunctionsCell,
) {
    let cfg = match fetch_config(iii).await {
        Ok(cfg) => cfg,
        Err(e) => {
            tracing::error!(error = %e, "config-change: fetch failed; keeping previous config");
            return;
        }
    };

    let old = cell.read().await.clone();
    if old.boot_signature() != cfg.boot_signature() {
        replace_slot(&handles.sweep, observe_sweep(iii, &cfg));
        tracing::info!("harness pending-sweep observer replaced (sweep_expression changed)");
    }

    let mut chat_settings_changed =
        crate::functions::chat_settings::ChatSettings::changed(&old, &cfg);
    if let Some(event) = &mut chat_settings_changed {
        let functions = functions.read().await.clone();
        event["settings"]["notices"]["phone_available"] =
            json!(crate::notices::phone_available(&cfg, &functions));
    }
    apply_config(cell, cfg).await;
    tracing::info!("harness configuration reloaded");
    if let Some(event) = chat_settings_changed {
        crate::events::emit_void(iii, crate::functions::chat_settings::ON_CHANGED_FN, event).await;
    }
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
                    timeout_ms: Some(CONFIG_TIMEOUT_MS),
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
                if attempt < CONFIG_RETRIES {
                    tracing::warn!(function_id, attempt, error = %last_err, "configuration RPC failed; retrying");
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

    /// Preserve operator settings when configuration lookup fails for another reason.
    #[test]
    fn missing_entry_detection_does_not_mask_service_failures() {
        assert!(super::is_not_found("NOT_FOUND"));
        assert!(super::is_not_found(
            "remote error (NOT_FOUND): configuration not found"
        ));
        assert!(super::is_not_found(
            "configuration::get failed after 3 attempts: remote error (NOT_FOUND): missing"
        ));
        assert!(!super::is_not_found("function_not_found"));
        assert!(!super::is_not_found("statement_not_found"));
        assert!(!super::is_not_found("RESOURCE_NOT_FOUND"));
        assert!(!super::is_not_found(
            "remote error (ADAPTER_ERROR): NOT_FOUND"
        ));
        assert!(!super::is_not_found(
            "remote error (OTHER): remote error (NOT_FOUND): nested"
        ));
        assert!(!super::is_not_found(
            "configuration::get failed after 3 attempts: function_not_found"
        ));
    }

    use super::*;

    #[test]
    fn is_legacy_harness_value_detects_old_entry_shape() {
        assert!(is_legacy_harness_value(&json!({
            "permissions": { "default_mode": "manual" }
        })));
        assert!(is_legacy_harness_value(&json!({
            "providers": { "anthropic": {} }
        })));
        assert!(!is_legacy_harness_value(&WorkerConfig::default().to_json()));
        assert!(!is_legacy_harness_value(&json!(null)));
    }

    #[test]
    fn drop_provider_identity_prompt_preserves_other_stored_settings() {
        let mut stored = json!({
            "provider_identity_prompt": true,
            "default_max_turns": "${MAX_TURNS:500}",
            "nested": { "provider_identity_prompt": true }
        });

        assert!(migrate_stored_config(&mut stored));
        assert_eq!(
            stored,
            json!({
                "default_max_turns": "${MAX_TURNS:500}",
                "nested": { "provider_identity_prompt": true }
            })
        );
    }

    #[test]
    fn provider_identity_prompt_migration_preserves_an_intervening_update() {
        let mut expected = json!({ "provider_identity_prompt": true, "turns": 1 });
        let first_write = json!({ "turns": 1 });

        let rebased = reconcile_migration_write(
            &mut expected,
            &first_write,
            json!({ "provider_identity_prompt": false, "turns": 2 }),
        )
        .expect("the intervening value needs a compensating write");

        assert_eq!(rebased, json!({ "turns": 2 }));
        assert!(reconcile_migration_write(&mut expected, &rebased, first_write).is_none());
    }

    #[test]
    fn exposure_migration_preserves_permissions_and_raw_placeholders() {
        let mut stored = json!({
            "default_functions": {
                "allow": ["state::get", "${EXTRA_FUNCTION:session::list}"],
                "deny": ["state::set"],
                "expose": "agent_trigger"
            },
            "default_max_turns": "${MAX_TURNS:37}"
        });
        let mut expected = stored.clone();
        expected["default_functions"]["expose"] = json!("agent_call");

        assert!(migrate_stored_config(&mut stored));
        assert_eq!(stored, expected);
        assert!(
            !migrate_stored_config(&mut stored),
            "migration is idempotent"
        );
    }

    #[test]
    fn exposure_migration_leaves_other_values_untouched() {
        for mut stored in [
            json!(null),
            json!({}),
            json!({"default_functions": null}),
            json!({"default_functions": {"allow": []}}),
            json!({"default_functions": {"expose": "native"}}),
            json!({"default_functions": {"expose": "agent_call"}}),
            json!({"default_functions": {"expose": "${EXPOSE:agent_call}"}}),
            json!({"default_functions": {"expose": "invalid"}}),
        ] {
            let original = stored.clone();
            assert!(!migrate_stored_config(&mut stored));
            assert_eq!(stored, original);
        }
    }

    #[test]
    fn exposure_migration_rebases_an_intervening_permission_change() {
        let mut expected = json!({"default_functions": {"expose": "agent_trigger"}});
        let first_write = json!({"default_functions": {"expose": "agent_call"}});
        let rebased = reconcile_migration_write(
            &mut expected,
            &first_write,
            json!({"default_functions": {
                "expose": "agent_trigger", "allow": ["state::get"], "deny": ["state::set"]
            }}),
        )
        .expect("preserve the intervening permissions");

        assert_eq!(
            rebased,
            json!({"default_functions": {
                "expose": "agent_call", "allow": ["state::get"], "deny": ["state::set"]
            }})
        );
        assert!(reconcile_migration_write(&mut expected, &rebased, first_write).is_none());
    }

    #[test]
    fn exposure_migration_preserves_an_intervening_native_mode() {
        let mut expected = json!({"default_functions": {"expose": "agent_trigger"}});
        let first_write = json!({"default_functions": {"expose": "agent_call"}});
        let native = json!({"default_functions": {"expose": "native", "allow": []}});

        assert_eq!(
            reconcile_migration_write(&mut expected, &first_write, native.clone()),
            Some(native)
        );
    }

    #[test]
    fn seeded_old_router_timeout_migrates_to_the_current_default() {
        let mut stored =
            json!({ "router_timeout_ms": 620000, "default_max_turns": "${MAX_TURNS:37}" });
        assert!(migrate_stored_config(&mut stored));
        assert_eq!(
            stored,
            json!({
                "router_timeout_ms": WorkerConfig::default().router_timeout_ms,
                "default_max_turns": "${MAX_TURNS:37}"
            })
        );
        assert!(
            !migrate_stored_config(&mut stored),
            "migration is idempotent"
        );
        for mut kept in [
            json!({ "router_timeout_ms": 900000 }),
            json!({ "router_timeout_ms": "${ROUTER_TIMEOUT_MS:620000}" }),
        ] {
            let original = kept.clone();
            assert!(!migrate_stored_config(&mut kept));
            assert_eq!(kept, original);
        }
    }

    /// A pre-release build kept the chat settings in the harness entry: they are taken
    /// for the chat entry and dropped from the harness entry, which then
    /// parses with harness 1.14's `WorkerConfig`.
    #[test]
    fn the_chat_settings_leave_the_harness_entry() {
        let mut stored = json!({
            "default_max_turns": "${MAX_TURNS:37}",
            "default_model": { "model": "anthropic::claude-haiku-5-5", "thinking_level": "low" },
            "folder_preload": ["coder::read-file"],
        });
        let moved = chat_keys(&stored);
        assert_eq!(
            Value::Object(moved),
            json!({
                "default_model": { "model": "anthropic::claude-haiku-5-5", "thinking_level": "low" },
                "folder_preload": ["coder::read-file"],
            })
        );
        assert!(migrate_stored_config(&mut stored));
        assert_eq!(stored, json!({ "default_max_turns": "${MAX_TURNS:37}" }));
        assert!(!migrate_stored_config(&mut stored));
        assert!(chat_keys(&json!({ "default_model": null })).is_empty());
        let expanded = json!({ "default_max_turns": 37 });
        assert!(crate::config::v1_14::WorkerConfig::from_json(&expanded).is_ok());
    }

    #[test]
    fn configuration_get_payload_keeps_raw_reads_separate_from_expanded_reads() {
        assert_eq!(
            configuration_get_payload(config_id(), true),
            json!({ "id": config_id(), "raw": true })
        );
        assert_eq!(
            configuration_get_payload(chat_config_id(), false),
            json!({ "id": "harness-chat", "raw": false })
        );
    }

    #[test]
    fn config_changes_select_updates_of_this_worker_s_entries_only() {
        assert_eq!(
            config_change_filters("harness", "harness-chat"),
            json!({
                "input.id": { "$in": ["harness", "harness-chat"] },
                "input.event_type": { "$eq": "configuration:updated" },
            })
        );
    }

    #[tokio::test]
    async fn apply_config_swaps_snapshot() {
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
        assert_eq!(cell.read().await.default_max_turns, 500);
        apply_config(
            &cell,
            WorkerConfig {
                default_max_turns: 99,
                ..WorkerConfig::default()
            },
        )
        .await;
        assert_eq!(cell.read().await.default_max_turns, 99);
    }
}
