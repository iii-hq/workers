//! Integration with the builtin `configuration` worker. The `console` entry is
//! the source of truth for the HTTP listener port, the ephemeral-state
//! `data_dir`, Console UI preferences and injectable-UI per-worker toggles.
//!
//! The workspace layout (tabs, panes, active tab) is deliberately NOT part of
//! the entry: it changes on every click, and the configuration YAML is meant
//! to be committed. It lives in `<data_dir>/workspace.json` instead
//! ([`crate::workspace_store`]); [`migrate_legacy_workspace`] moves the
//! `workspace` section entries written by older ADE versions still carry.
//!
//! The local YAML/CLI port is a first-registration seed and a fallback when the
//! configuration worker is unavailable. Once stored, `http_port` is fetched
//! before the listener binds and is applied live on `configuration:updated`.
//! Port changes use the same bind-new-before-stop-old strategy as the HTTP
//! worker: a failed bind leaves both the previous port snapshot and listener
//! untouched; a successful bind starts the replacement before gracefully
//! draining the old listener.
//!
//! Configuration integration remains best-effort so a directly-run ADE worker
//! can still serve when the configuration worker is disabled or unreachable.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::server::{self, AppState, ServerControlCell};
use crate::ui_assets::UiControl;
use crate::workspace_store::{WorkspaceStore, default_data_dir};

/// Live port snapshot used by `ade::status` and the rebind path.
pub type PortCell = Arc<RwLock<u16>>;

/// Serializes fetch → validate → bind → swap across overlapping update events.
pub type ApplyLock = Arc<tokio::sync::Mutex<()>>;

/// The runtime-owned slice of the broader Console configuration entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeConfig {
    pub http_port: u16,
    /// The stored `http_host`, when set. Boot-time only: read before the
    /// listener binds, never rebinds live.
    pub http_host: Option<std::net::IpAddr>,
    /// Directory for ephemeral per-instance state, as configured (NOT yet
    /// resolved — see [`RuntimeConfig::resolved_data_dir`]).
    pub data_dir: String,
    /// The stored `http_port_up_to`, when set; the seed file's value otherwise.
    pub http_port_up_to: Option<u16>,
    /// The stored `allowed_origins`, normalized, when set (bad entries
    /// skipped); the seed file's otherwise. Applies live.
    pub allowed_origins: Option<Vec<String>>,
    disabled_workers: HashSet<String>,
}

impl RuntimeConfig {
    pub fn fallback(http_port: u16, data_dir: &str) -> Self {
        Self {
            http_port,
            http_host: None,
            data_dir: data_dir.to_string(),
            http_port_up_to: None,
            allowed_origins: None,
            disabled_workers: HashSet::new(),
        }
    }

    /// `data_dir` resolved against the Compose project directory (or the
    /// process directory outside Compose); absolute and `~/` paths kept.
    pub fn resolved_data_dir(&self) -> std::path::PathBuf {
        iii_worker_paths::resolve_path(&self.data_dir)
    }
}

pub fn new_port_cell(http_port: u16) -> PortCell {
    Arc::new(RwLock::new(http_port))
}

pub const DEFAULT_CONFIG_ID: &str = "console";

/// The configuration entry this worker owns.
///
/// `III_CONFIG_NAME` when a supervisor set it, else the built-in name. A worker
/// that hardcodes its id turns that id into a global scarce name: two instances
/// share one entry and take turns overwriting it, and each write notifies both.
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
const CONFIG_TIMEOUT_MS: u64 = 5_000;
const CONFIG_RETRIES: u32 = 3;
const CONFIG_RETRY_BACKOFF_MS: u64 = 250;

/// The `console` entry schema. `http_port` is strictly bounded to a TCP port
/// and `data_dir` to a non-empty path; the UI-owned preference sections stay
/// deliberately permissive so their detailed shapes can evolve without an
/// ADE worker redeploy. Only the preference envelope — `traces.views[]`
/// entries carrying `id` and `name` — is pinned.
fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "http_port": {
                "type": "integer",
                "minimum": 0,
                "maximum": 65535,
                "default": 3113,
                "description": "Port the ADE serves on. No restart needed."
            },
            "http_port_up_to": {
                "type": "integer",
                "minimum": 0,
                "maximum": 65535,
                "default": 3999,
                "description": "Highest port tried when http_port is in use: the ADE binds the first free port from http_port up to this one, in order."
            },
            "http_host": {
                "type": "string",
                "minLength": 1,
                "default": "127.0.0.1",
                "description": "127.0.0.1 keeps the ADE on this machine. 0.0.0.0 exposes it unauthenticated, so put an authenticated TLS proxy in front. Applies at next start."
            },
            "allowed_origins": {
                "type": "array",
                "items": { "type": "string", "pattern": "^https?://[^/?#@\\s]+/?$" },
                "default": [],
                "description": "Origins a browser may use the ADE from when it is served under a host name, such as https://console.example behind a TLS proxy. A page opened by IP address or localhost needs no entry. No restart needed."
            },
            "data_dir": {
                "type": "string",
                "minLength": 1,
                "default": default_data_dir(),
                "description": "Where the ADE keeps your tab and pane layout. A new folder starts with the default layout."
            },
            "traces": {
                "type": "object",
                "description": "Traces preferences.",
                "properties": {
                    "views": {
                        "type": "array",
                        "description": "Saved trace views.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "name": { "type": "string" }
                            },
                            "required": ["id", "name"],
                            "additionalProperties": true
                        }
                    },
                    "activeViewId": {
                        "type": ["string", "null"],
                        "description": "View shown when Traces opens. Null shows all traces."
                    },
                    "followTurns": {
                        "type": "boolean",
                        "description": "Opens the trace of the active chat's live turn."
                    }
                },
                "additionalProperties": true
            },
            "onboarding": {
                "type": "object",
                "description": "First-run setup.",
                "properties": {
                    "auto_open": {
                        "type": "boolean",
                        "default": true,
                        "description": "Opens setup until a model is connected. Set false for a deployed ADE."
                    },
                    "worker_sources": {
                        "type": "object",
                        "description": "For development: where setup installs each worker from, by registry name.",
                        "additionalProperties": true
                    }
                },
                "additionalProperties": true
            },
            "tabs": {
                "type": "object",
                "description": "Tab preferences.",
                "properties": {
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 64,
                        "default": 10,
                        "description": "Most tabs you can have open. Lowering it closes no tabs."
                    }
                },
                "additionalProperties": true
            },
            "injectableUi": {
                "type": "object",
                "description": "Worker pages and forms in the ADE.",
                "properties": {
                    "disabledWorkers": {
                        "type": "array",
                        "description": "Workers whose ADE pages and forms are off. The ADE itself can't be turned off.",
                        "items": { "type": "string" }
                    }
                },
                "additionalProperties": true
            }
        },
        "additionalProperties": true
    })
}

/// Out-of-the-box port and preferences seeded when the entry has never been
/// configured.
///
/// - `views`: `view-sessions` groups traces by `iii.session.id` (stamped on
///   every harness turn span, so no trace is dropped for lacking it — the
///   engine's `group_by` skips spans without the grouping attribute, and
///   `iii.session.name` only exists once a session has a title) and labels
///   rows with the tag message; `activeViewId` selects it out of the box, and the
///   frontend falls back to the same id when the pointer is absent
///   (`DEFAULT_VIEW_ID` in web tracesViews.ts — keep the id in sync).
/// - `followTurns`: follow the active chat's live turn — on out of the box
///   (the frontend also defaults to on when the flag is absent).
/// - `spanFilters`: detail-view funnel defaults — hide the chatty
///   `harness::send` span group and the session/context bookkeeping workers.
fn default_value(http_port: u16, data_dir: &str) -> Value {
    json!({
        "http_port": http_port,
        "data_dir": data_dir,
        "traces": {
            "views": [{
                "id": "view-sessions",
                "name": "sessions",
                "groupBy": "iii.session.id",
                "hiddenFunctions": [],
                "label": { "mode": "attribute", "attribute": "iii.tag.message" },
                "filters": {}
            }],
            "activeViewId": "view-sessions",
            "followTurns": true,
            "spanFilters": {
                "hiddenGroups": ["harness::send"],
                "hiddenWorkers": ["context-manager", "session-manager"]
            }
        },
        "tabs": {
            "limit": 10
        },
        "injectableUi": {
            "disabledWorkers": []
        }
    })
}

/// Register the `console` configuration entry. `seed_http_port` and
/// `seed_data_dir` are included in `initial_value` only when no value is
/// stored, so runtime edits survive restarts. Callers intentionally treat
/// errors as best-effort fallbacks.
pub async fn register_console_config(
    iii: &IIIClient,
    seed_http_port: u16,
    seed_data_dir: &str,
) -> Result<(), String> {
    iii_console_ui::register_configuration_identity(iii, "ade", config_id());
    let existing = existing_value(iii)
        .await
        .map_err(|error| format!("console configuration lookup failed: {error}"))?;
    // Entries created by older ADE versions already contain preferences
    // but no port. Backfill the active local seed after the schema refresh so
    // the configuration form displays the listener's real value and future
    // restarts no longer depend on a possibly-changed local seed.
    let backfill = existing.as_ref().and_then(|value| {
        let mut value = value.as_object()?.clone();
        if value.contains_key("http_port") {
            return None;
        }
        value.insert("http_port".to_string(), json!(seed_http_port));
        Some(Value::Object(value))
    });

    let mut payload = json!({
        "id": config_id(),
        "name": "ADE",
        "description": "Server, layout and trace settings for the ADE.",
        "schema": schema(),
        "metadata": { "ui_form": DEFAULT_CONFIG_ID },
    });
    // The port seed is forwarded unconditionally: `configuration::ensure`
    // installs it atomically ONLY against an absent/null entry, so a stored
    // console entry is preserved without a client-side read-then-register race.
    payload["initial_value"] = default_value(seed_http_port, seed_data_dir);

    ensure_configuration(iii, payload).await?;
    if let Some(value) = backfill {
        set_value(iii, value).await?;
        tracing::info!(
            id = config_id(),
            http_port = seed_http_port,
            "backfilled http_port in existing console configuration"
        );
    }
    tracing::info!(id = config_id(), "console configuration registered");
    Ok(())
}

/// One entry per engine, shared across ADE instances. A format change must
/// never replace the listener, allowed origins or worker visibility settings.
pub async fn register_date_time(iii: &IIIClient) -> Result<(), String> {
    const ID: &str = "console-date-time";
    if config_id() == ID {
        return Err(format!("{ID} is already the ADE runtime configuration"));
    }
    let payload = json!({
        "id": ID,
        "name": "Date and time",
        "description": "Display preferences shared by browsers on this engine.",
        "initial_value": { "date": "system", "clock": "system" },
        "schema": {
            "type": "object",
            "description": "Date and time display for all browsers on this engine. Set in General settings.",
            "properties": {
                "date": {
                    "type": "string",
                    "enum": ["system", "dmy-dot", "dmy", "mdy", "ymd"],
                    "default": "system",
                    "description": "Date format, for example 23.12.2026, 23/12/2026, 12/23/2026 or 2026-12-23."
                },
                "clock": {
                    "type": "string",
                    "enum": ["system", "12h", "24h"],
                    "default": "system",
                    "description": "Clock format. Times stay in the browser's time zone."
                }
            }
        }
    });
    ensure_configuration(iii, payload).await
}

/// Initialize atomically when supported, otherwise use the warned legacy path.
async fn ensure_configuration(iii: &IIIClient, payload: serde_json::Value) -> Result<(), String> {
    initialization::ensure_with(payload, |function, payload| {
        call_configuration_with_retry(iii, function, payload)
    })
    .await
}

// The shared module also carries `get_value_with`, which this worker does
// not call (the ide worker does).
#[allow(dead_code)]
#[path = "../../crates/config-client/src/initialization.rs"]
mod initialization;

const CONFIG_CHANGE_FN_ID: &str = "ade::on-config-change";
/// The configuration worker's change event, observed for this entry.
const ON_UPDATED_FN: &str = "configuration::on-updated";

/// Fetch the runtime-owned fields from the authoritative entry. A missing
/// `http_port` or `data_dir` (including entries created by older ADE
/// versions) retains the supplied seed/fallback value.
pub async fn fetch_runtime_config(
    iii: &IIIClient,
    fallback_http_port: u16,
    fallback_data_dir: &str,
) -> Result<RuntimeConfig, String> {
    let value = existing_value(iii).await?;
    runtime_config_from(value.as_ref(), fallback_http_port, fallback_data_dir)
}

fn runtime_config_from(
    value: Option<&Value>,
    fallback_http_port: u16,
    fallback_data_dir: &str,
) -> Result<RuntimeConfig, String> {
    let http_port = match value.and_then(|value| value.get("http_port")) {
        None => fallback_http_port,
        Some(Value::Number(number)) => number
            .as_u64()
            .and_then(|port| u16::try_from(port).ok())
            .ok_or_else(|| {
                "stored `console.http_port` must be an integer from 0 to 65535".to_string()
            })?,
        Some(_) => {
            return Err(
                "stored `console.http_port` must be an integer from 0 to 65535".to_string(),
            );
        }
    };

    let http_host = match value.and_then(|value| value.get("http_host")) {
        None | Some(Value::Null) => None,
        Some(Value::String(host)) => Some(host.trim().parse().map_err(|_| {
            format!(
                "stored `console.http_host` {host:?} is not an IP address; use 0.0.0.0, 127.0.0.1 or an interface address"
            )
        })?),
        Some(_) => {
            return Err("stored `console.http_host` must be an IP address string".to_string())
        }
    };

    let data_dir = match value.and_then(|value| value.get("data_dir")) {
        None | Some(Value::Null) => fallback_data_dir.to_string(),
        Some(Value::String(dir)) if !dir.trim().is_empty() => dir.trim().to_string(),
        Some(_) => return Err("stored `console.data_dir` must be a non-empty path".to_string()),
    };

    let http_port_up_to = match value.and_then(|value| value.get("http_port_up_to")) {
        None | Some(Value::Null) => None,
        Some(Value::Number(number)) => Some(
            number
                .as_u64()
                .and_then(|port| u16::try_from(port).ok())
                .ok_or_else(|| {
                    "stored `console.http_port_up_to` must be an integer from 0 to 65535"
                        .to_string()
                })?,
        ),
        Some(_) => {
            return Err(
                "stored `console.http_port_up_to` must be an integer from 0 to 65535".to_string(),
            );
        }
    };

    // A bad entry is skipped with a warning rather than failing the whole
    // entry: that would drop the port, host and data_dir along with it.
    let allowed_origins = match value.and_then(|value| value.get("allowed_origins")) {
        None | Some(Value::Null) => None,
        Some(Value::Array(entries)) => Some(
            entries
                .iter()
                .filter_map(|entry| {
                    let parsed = match entry {
                        Value::String(origin) => crate::config::normalize_origin(origin),
                        _ => Err("allowed_origins entry is not a string".to_string()),
                    };
                    parsed
                        .map_err(|error| {
                            tracing::warn!(%error, "skipping a stored `console.allowed_origins` entry")
                        })
                        .ok()
                })
                .collect(),
        ),
        Some(_) => {
            tracing::warn!("stored `console.allowed_origins` is not a list; ignoring it");
            None
        }
    };

    Ok(RuntimeConfig {
        http_port,
        http_host,
        data_dir,
        http_port_up_to,
        allowed_origins,
        disabled_workers: value.map(disabled_workers_from).unwrap_or_default(),
    })
}

/// One-time move of the `workspace` section (tabs, panes, active pointer)
/// out of the configuration entry into the workspace store. Older ADE
/// versions persisted the layout there; it is ephemeral state and the YAML is
/// meant to be committed. The stored layout is imported only when the file
/// does not exist yet (a file already there is the newer truth); the section
/// is removed from the entry either way. `Ok(true)` when the entry changed.
pub async fn migrate_legacy_workspace(
    iii: &IIIClient,
    workspace: &WorkspaceStore,
) -> Result<bool, String> {
    let Some(Value::Object(mut entry)) = existing_value(iii).await? else {
        return Ok(false);
    };
    let Some(legacy) = entry.remove("workspace") else {
        return Ok(false);
    };
    let imported = match legacy {
        Value::Object(_) if !workspace.exists().await => {
            workspace.save(&legacy).await?;
            true
        }
        _ => false,
    };
    set_value(iii, Value::Object(entry)).await?;
    tracing::info!(
        id = config_id(),
        path = %workspace.path().await.display(),
        imported,
        "moved the legacy workspace layout out of the console configuration entry"
    );
    Ok(true)
}

/// Apply the runtime UI slice fetched during boot.
pub async fn apply_runtime_ui(config: &RuntimeConfig, control: Option<&UiControl>) {
    if let Some(control) = control {
        control
            .set_disabled_workers(config.disabled_workers.clone())
            .await;
    }
}

/// Register the configuration update handler and observe
/// `configuration::on-updated` for this entry with it. Every delivery
/// re-fetches the authoritative value under `apply_lock`; the discoverable
/// handler never trusts caller-supplied payload data. The observer stays
/// `pending` while the configuration worker is absent.
pub fn register_config_observer(
    iii: &Arc<IIIClient>,
    port: PortCell,
    state: AppState,
    server_control: ServerControlCell,
    ui_control: Option<UiControl>,
    workspace: Arc<WorkspaceStore>,
    apply_lock: ApplyLock,
) {
    let iii_for_fn = iii.clone();
    iii.register_function(
        CONFIG_CHANGE_FN_ID,
        RegisterFunction::new_async(move |_: ConfigChangeRequest| {
            let iii = iii_for_fn.clone();
            let port = port.clone();
            let state = state.clone();
            let server_control = server_control.clone();
            let ui_control = ui_control.clone();
            let workspace = workspace.clone();
            let apply_lock = apply_lock.clone();
            async move {
                apply_current_config(
                    &iii,
                    &port,
                    &state,
                    &server_control,
                    ui_control.as_ref(),
                    &workspace,
                    &apply_lock,
                )
                .await;
                Ok::<_, Error>(ConfigChangeAck { ok: true })
            }
        })
        .description(
            "Internal: re-apply the ADE HTTP port, data directory and injectable-UI \\
             toggles when its configuration entry changes.",
        )
        .metadata(json!({ "internal": true })),
    );

    // The observer lives as long as the worker's connection; dropping the
    // handle does not dispose it.
    iii.observe(
        Source::function(ON_UPDATED_FN)
            .namespace("default")
            .filters(update_filters())
            .capture([Capture::Output]),
        CONFIG_CHANGE_FN_ID,
    );
}

/// Selects the `configuration:updated` events of the console entry.
fn update_filters() -> Value {
    json!({
        "input.id": { "$eq": config_id() },
        "input.event_type": { "$eq": "configuration:updated" },
    })
}

/// Catch up once the observer is in place, and serve as the observer
/// target's body.
/// Errors are logged and keep the previous listener/runtime state intact.
pub async fn apply_current_config(
    iii: &IIIClient,
    port: &PortCell,
    state: &AppState,
    server_control: &ServerControlCell,
    ui_control: Option<&UiControl>,
    workspace: &WorkspaceStore,
    apply_lock: &ApplyLock,
) {
    let _guard = apply_lock.lock().await;
    let current_port = *port.read().await;
    // A stored `data_dir` that is missing or invalid keeps the directory the
    // store is currently pointed at, exactly like the port keeps its snapshot.
    let current_data_dir = workspace.dir().await.to_string_lossy().into_owned();
    let candidate = match fetch_runtime_config(iii, current_port, &current_data_dir).await {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(%error, "console config-change fetch failed; keeping previous state");
            return;
        }
    };

    // An absent stored bound falls back to the seed, exactly as at startup.
    server::set_port_up_to(
        candidate
            .http_port_up_to
            .unwrap_or_else(server::seed_port_up_to),
    );
    if candidate.http_port != current_port {
        if let Err(error) = rebind(port, state, server_control, candidate.http_port).await {
            tracing::error!(
                %error,
                old = current_port,
                new = candidate.http_port,
                "ADE rebind failed; keeping previous port and listener"
            );
            return;
        }
        tracing::info!(
            old = current_port,
            new = candidate.http_port,
            "ADE server rebound after configuration change; old port shutting down"
        );
    }

    let next_data_dir = candidate.resolved_data_dir();
    if workspace.set_dir(next_data_dir.clone()).await {
        tracing::info!(
            data_dir = %next_data_dir.display(),
            "ADE workspace store re-pointed after configuration change"
        );
    }

    server::set_allowed_origins(
        candidate
            .allowed_origins
            .clone()
            .unwrap_or_else(server::seed_allowed_origins),
    );

    apply_runtime_ui(&candidate, ui_control).await;
}

/// Rebind the ADE listener with the HTTP worker's bind-new-before-stop-old
/// ordering. All fallible work completes before the live port snapshot or
/// current-server slot changes.
async fn rebind(
    port: &PortCell,
    state: &AppState,
    control: &ServerControlCell,
    new_port: u16,
) -> anyhow::Result<()> {
    // The live listener already holds the requested port (it fell back onto
    // it earlier): keep it. Binding again would fall back past it.
    if new_port != 0 && server::bound_port() == Some(new_port) && control.lock().await.is_some() {
        *port.write().await = new_port;
        return Ok(());
    }
    let listener = server::bind_listener_in_range(new_port).await?;
    let bound_port = listener.local_addr().map(|addr| addr.port()).ok();
    let new_control = server::spawn_server(listener, state.clone());

    let old = {
        let mut current = control.lock().await;
        if current.is_none() {
            server::stop_old_server(new_control);
            anyhow::bail!("ADE server is already shut down");
        }

        // The snapshot keeps the requested port for configuration
        // comparisons; status reads the bound one.
        *port.write().await = new_port;
        if let Some(bound) = bound_port {
            server::record_bound_port(bound);
        }
        current.replace(new_control)
    };

    if let Some(old) = old {
        server::stop_old_server(old);
    }
    Ok(())
}

/// Tolerant extraction: non-object sections and non-string entries are
/// ignored rather than failing the whole apply.
fn disabled_workers_from(value: &Value) -> HashSet<String> {
    value
        .get("injectableUi")
        .and_then(|ui| ui.get("disabledWorkers"))
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ConfigChangeAck {
    pub ok: bool,
}

#[derive(Debug, Default, Clone, serde::Deserialize, schemars::JsonSchema)]
pub struct ConfigChangeRequest {}

/// `Ok(None)` when the entry does not exist or holds `null`.
pub(crate) async fn existing_value(iii: &IIIClient) -> Result<Option<Value>, String> {
    let stored = initialization::get_value_with(config_id(), |function, payload| {
        call_configuration_with_retry(iii, function, payload)
    })
    .await?;
    Ok(stored.filter(|value| !value.is_null()))
}

/// Replace the stored `console` entry wholesale (`configuration::set`).
pub(crate) async fn set_value(iii: &IIIClient, value: Value) -> Result<(), String> {
    call_configuration_with_retry(
        iii,
        "configuration::set",
        json!({ "id": config_id(), "value": value }),
    )
    .await
    .map(|_| ())
}

pub(crate) async fn call_configuration_with_retry(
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

    #[test]
    fn shared_reader_matches_only_the_missing_entry_envelope_code() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        assert_missing_entry_contract(|error| {
            runtime
                .block_on(initialization::get_value_with(config_id(), |_, _| {
                    std::future::ready(Err(error.to_string()))
                }))
                .is_ok_and(|value| value.is_none())
        });
    }

    use super::*;

    #[test]
    fn disabled_workers_parse_matrix() {
        let none = json!({});
        assert!(disabled_workers_from(&none).is_empty());

        let empty = json!({ "injectableUi": { "disabledWorkers": [] } });
        assert!(disabled_workers_from(&empty).is_empty());

        let two = json!({ "injectableUi": { "disabledWorkers": ["state", "grok"] } });
        let parsed = disabled_workers_from(&two);
        assert_eq!(parsed.len(), 2);
        assert!(parsed.contains("state"));
        assert!(parsed.contains("grok"));

        // Junk entries are skipped, not fatal — a hand-edited entry must
        // never wedge the apply.
        let junk = json!({ "injectableUi": { "disabledWorkers": ["state", 7, null, {}] } });
        assert_eq!(disabled_workers_from(&junk).len(), 1);
        let wrong_shape = json!({ "injectableUi": "nope" });
        assert!(disabled_workers_from(&wrong_shape).is_empty());
    }

    #[test]
    fn schema_pins_the_injectable_ui_section() {
        let s = schema();
        let section = &s["properties"]["injectableUi"]["properties"]["disabledWorkers"];
        assert_eq!(section["type"], "array");
        assert_eq!(section["items"]["type"], "string");
        let description = s["properties"]["injectableUi"]["description"]
            .as_str()
            .unwrap();
        assert!(description.contains("Worker pages"), "{description}");
    }

    #[test]
    fn schema_exposes_the_tab_limit() {
        let limit = &schema()["properties"]["tabs"]["properties"]["limit"];
        assert_eq!(limit["type"], "integer");
        assert_eq!(limit["minimum"], 1);
        assert_eq!(limit["maximum"], 64);
        assert_eq!(limit["default"], 10);
        // The out-of-the-box entry states the same number, so the form shows
        // it rather than an empty field.
        assert_eq!(default_value(3113, "data/ade")["tabs"]["limit"], 10);
    }

    #[test]
    fn schema_exposes_the_onboarding_switch() {
        let section = &schema()["properties"]["onboarding"]["properties"];
        assert_eq!(section["auto_open"]["type"], "boolean");
        assert_eq!(section["auto_open"]["default"], true);
        assert_eq!(section["worker_sources"]["type"], "object");
    }

    #[test]
    fn stored_allowed_origins_are_normalized_and_bad_entries_skipped() {
        let config = runtime_config_from(
            Some(&json!({ "allowed_origins": ["https://Console.Example:443", "console.example", 1] })),
            3113,
            "data/ade",
        )
        .unwrap();
        assert_eq!(
            config.allowed_origins,
            Some(vec!["https://console.example".to_string()])
        );
        assert_eq!(
            runtime_config_from(Some(&json!({})), 3113, "data/ade")
                .unwrap()
                .allowed_origins,
            None
        );
        // Not a list: ignored, and the rest of the entry still applies.
        let config = runtime_config_from(
            Some(&json!({ "allowed_origins": "https://console.example", "http_port": 4000 })),
            3113,
            "data/ade",
        )
        .unwrap();
        assert_eq!(config.allowed_origins, None);
        assert_eq!(config.http_port, 4000);
    }

    #[test]
    fn stored_http_host_is_read_for_the_next_start() {
        let local =
            runtime_config_from(Some(&json!({ "http_host": "127.0.0.1" })), 3113, "data/ade")
                .unwrap();
        assert_eq!(local.http_host, Some("127.0.0.1".parse().unwrap()));
        assert_eq!(
            runtime_config_from(Some(&json!({})), 3113, "data/ade")
                .unwrap()
                .http_host,
            None
        );
        assert!(
            runtime_config_from(Some(&json!({ "http_host": "localhost" })), 3113, "data/ade")
                .is_err()
        );
        assert_eq!(schema()["properties"]["http_host"]["default"], "127.0.0.1");
    }

    #[test]
    fn stored_http_port_up_to_is_read_and_validated() {
        let parsed =
            runtime_config_from(Some(&json!({ "http_port_up_to": 3200 })), 3113, "data/ade")
                .unwrap();
        assert_eq!(parsed.http_port_up_to, Some(3200));
        assert_eq!(
            runtime_config_from(None, 3113, "data/ade")
                .unwrap()
                .http_port_up_to,
            None
        );
        assert!(
            runtime_config_from(Some(&json!({ "http_port_up_to": "x" })), 3113, "data/ade")
                .is_err()
        );
        assert_eq!(schema()["properties"]["http_port_up_to"]["default"], 3999);
    }

    #[test]
    fn schema_exposes_the_live_http_port() {
        let port = &schema()["properties"]["http_port"];
        assert_eq!(port["type"], "integer");
        assert_eq!(port["minimum"], 0);
        assert_eq!(port["maximum"], 65_535);
        assert_eq!(port["default"], 3113);
    }

    #[test]
    fn schema_exposes_the_data_dir() {
        let dir = &schema()["properties"]["data_dir"];
        assert_eq!(dir["type"], "string");
        assert_eq!(dir["minLength"], 1);
        assert_eq!(dir["default"], "data/ade");
        // The layout is ephemeral: it must never be pinned into the entry.
        assert!(schema()["properties"].get("workspace").is_none());
    }

    #[test]
    fn runtime_port_uses_stored_value_or_fallback() {
        let stored = json!({
            "http_port": 9123,
            "injectableUi": { "disabledWorkers": ["state"] }
        });
        let parsed = runtime_config_from(Some(&stored), 3113, "data/ade").unwrap();
        assert_eq!(parsed.http_port, 9123);
        assert!(parsed.disabled_workers.contains("state"));

        assert_eq!(
            runtime_config_from(Some(&json!({})), 4555, "data/ade")
                .unwrap()
                .http_port,
            4555
        );
        assert_eq!(
            runtime_config_from(None, 4666, "data/ade")
                .unwrap()
                .http_port,
            4666
        );
        assert!(
            runtime_config_from(Some(&json!({ "http_port": 70_000 })), 3113, "data/ade").is_err()
        );
        assert!(
            runtime_config_from(Some(&json!({ "http_port": "3113" })), 3113, "data/ade").is_err()
        );
    }

    #[test]
    fn runtime_data_dir_uses_stored_value_or_fallback() {
        let stored = json!({ "http_port": 3113, "data_dir": "  /var/lib/iii/ade  " });
        let parsed = runtime_config_from(Some(&stored), 3113, "data/ade").unwrap();
        assert_eq!(parsed.data_dir, "/var/lib/iii/ade");
        assert_eq!(
            parsed.resolved_data_dir(),
            std::path::PathBuf::from("/var/lib/iii/ade")
        );

        // Entries written before `data_dir` existed keep the seed.
        assert_eq!(
            runtime_config_from(Some(&json!({ "http_port": 3113 })), 3113, "data/elsewhere")
                .unwrap()
                .data_dir,
            "data/elsewhere"
        );
        assert_eq!(
            runtime_config_from(Some(&json!({ "data_dir": null })), 3113, "data/ade")
                .unwrap()
                .data_dir,
            "data/ade"
        );
        assert_eq!(
            runtime_config_from(None, 3113, "data/ade")
                .unwrap()
                .data_dir,
            "data/ade"
        );
        for bad in [
            json!({ "data_dir": "" }),
            json!({ "data_dir": "   " }),
            json!({ "data_dir": 7 }),
        ] {
            assert!(
                runtime_config_from(Some(&bad), 3113, "data/ade").is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn seed_groups_sessions_by_id_not_name() {
        // Grouping must key on `iii.session.id` — the engine's `group_by`
        // drops spans lacking the attribute, and `iii.session.name` is only
        // stamped once a session has a title, which hid every untitled
        // session's traces from the default view.
        let v = default_value(3113, "data/ade");
        let view = &v["traces"]["views"][0];
        assert_eq!(view["id"], "view-sessions");
        assert_eq!(view["groupBy"], "iii.session.id");
        assert_eq!(v["traces"]["activeViewId"], "view-sessions");
        assert_eq!(v["http_port"], 3113);
    }

    #[test]
    fn seed_carries_the_data_dir_and_no_workspace() {
        let v = default_value(3113, "data/custom");
        assert_eq!(v["data_dir"], "data/custom");
        assert!(v.get("workspace").is_none());
    }

    #[test]
    fn seed_starts_with_no_disabled_workers() {
        let v = default_value(3113, "data/ade");
        assert!(disabled_workers_from(&v).is_empty());
        assert!(
            v["injectableUi"]["disabledWorkers"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    async fn wait_for_connection(port: u16, expected: bool) -> bool {
        for _ in 0..50 {
            let connected = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok();
            if connected == expected {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    #[tokio::test]
    async fn rebind_starts_new_port_before_stopping_old_listener() {
        let state = AppState::new(Arc::new("ws://127.0.0.1:1".to_string()), None, None, None);
        // Let each listener retain its OS-assigned port from the first bind.
        // Probing then releasing a free port races concurrent socket users.
        let handle = server::start(0, state.clone()).await.unwrap();
        let old_port = handle.local_addr.port();
        let port = new_port_cell(old_port);

        assert!(wait_for_connection(old_port, true).await);
        rebind(&port, &state, &handle.control, 0).await.unwrap();

        // The snapshot holds the requested setting; the handle has the
        // actual ephemeral port selected while the old listener was bound.
        assert_eq!(*port.read().await, 0);
        let new_port = handle.current_addr().await.unwrap().port();
        assert_ne!(new_port, old_port);
        assert!(wait_for_connection(new_port, true).await);
        assert!(wait_for_connection(old_port, false).await);

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn failed_rebind_keeps_old_port_and_listener() {
        // Reserve the exact interface rebind uses. On macOS a wildcard
        // listener does not necessarily prevent a loopback bind to the same port.
        let occupied = tokio::net::TcpListener::bind((server::bind_host(), 0))
            .await
            .unwrap();
        let occupied_port = occupied.local_addr().unwrap().port();
        let state = AppState::new(Arc::new("ws://127.0.0.1:1".to_string()), None, None, None);
        let handle = server::start(0, state.clone()).await.unwrap();
        let old_port = handle.local_addr.port();
        let port = new_port_cell(old_port);

        assert!(
            rebind(&port, &state, &handle.control, occupied_port)
                .await
                .is_err()
        );
        assert_eq!(*port.read().await, old_port);
        assert_eq!(handle.current_addr().await.unwrap().port(), old_port);
        assert!(wait_for_connection(old_port, true).await);

        drop(occupied);
        handle.shutdown().await;
    }
}
