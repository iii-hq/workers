//! Integration with the builtin `configuration` worker.
//!
//! The worker registers its config schema under the id `http` (what the console
//! renders as an editable form), reads the authoritative value before binding,
//! and hot-applies `configuration:updated` events (it observes
//! `configuration::on-updated`) onto a shared [`ConfigCell`].
//!
//! ## What reloads live vs. restart-only
//!
//! The request handler reads the config from the cell **per request**, so the
//! fields it consumes hot-reload without a restart:
//!
//! - `middleware` — the global middleware chain.
//! - `default_timeout` — the request timeout (the 504, read by the
//!   [`crate::server::HotRouter`]), and the per-request invocation,
//!   middleware, and streaming-drain timeouts read inside the handler and
//!   `http::on-request`'s deliver hook.
//!
//! The CORS layer and the `ConcurrencyLimitLayer` are baked into the axum
//! `Router` at build time, but the server holds it behind a swappable
//! [`crate::server::HotRouter`] (Phase A). On a **same-address** config change,
//! [`on_config_change`] rebuilds those layers via
//! [`crate::server::rebuild_layers`], so `cors` / `concurrency_request_limit`
//! also take effect live without dropping the listener.
//!
//! A `host` / `port` change **rebinds** the listener live (Phase B): the new
//! address is bound first (a failed bind keeps the old server), the new server
//! is spawned over the shared router cell + state, and the old server is then
//! gracefully shut down. See [`on_config_change`] and the shared
//! [`crate::server::ServerControlCell`].
//!
//! [`on_config_change`] is serialized end-to-end by an [`ApplyLock`]: the SDK
//! dispatches each function invocation via `tokio::spawn`, so overlapping
//! `configuration:updated` events could otherwise interleave their
//! [`ConfigCell`] / [`crate::server::ServerControlCell`] mutations. Mirrors
//! the engine's `apply_lock` (`api_core.rs`).

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::fx::{Call, Fx, Read};
use iii_sdk::{CallRequest, Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use crate::fx::{BoundListeners, ConfigurationEnsure, ConfigurationGet, ConfigurationRegister};
use tokio::sync::RwLock;

use crate::config::RestApiConfig;
use crate::server::{self, HotRouter, ServerControlCell};

/// Shared, swappable config snapshot. The handler reads it per-request so
/// `middleware`/`default_timeout` changes take effect without a restart.
pub type ConfigCell = Arc<RwLock<Arc<RestApiConfig>>>;

/// Serializes concurrent `on_config_change` runs. The SDK dispatches each
/// function invocation via `tokio::spawn`, so two `http::on-config-change`
/// invocations (rapid configuration edits) can run concurrently; without this
/// lock they could re-fetch, validate, and swap the [`ConfigCell`] /
/// [`ServerControlCell`] out of order, leaving the config cell disagreeing
/// with the actually-bound listener. Mirrors the engine's `apply_lock`
/// (`engine/src/workers/rest_api/api_core.rs`).
pub type ApplyLock = Arc<tokio::sync::Mutex<ReloadState>>;

/// Outcome of the latest configuration reload, guarded by [`ApplyLock`] so a
/// status read waits for an in-flight reload and then sees its result.
#[derive(Debug, Default)]
pub struct ReloadState {
    /// Last reload failure (fetch, validation or bind, e.g. port in use);
    /// cleared by the next successful reload.
    pub last_error: Option<String>,
}

pub const DEFAULT_CONFIG_ID: &str = "http";

/// The configuration entry this worker owns.
///
/// `III_CONFIG_NAME` when a supervisor set it, else the built-in name. A worker
/// that hardcodes its id turns that id into a global scarce name: two instances
/// share one entry and take turns overwriting it, and each write wakes both.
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
const CONFIG_FN_ID: &str = "http::on-config-change";
/// The engine's configuration change events, hosted in `default`.
const CONFIG_UPDATED_FN: &str = "configuration::on-updated";
const CONFIG_RETRIES: u32 = 3;
const CONFIG_RETRY_BACKOFF_MS: u64 = 250;
/// Upper bound on every `configuration::*` bus call (mirrors the engine's
/// `CONFIG_BUS_TIMEOUT` of 10s): a hung provider must not wedge boot or reload.
const CONFIG_BUS_TIMEOUT_MS: u64 = 10_000;

/// Wrap a config in a fresh cell (used at boot).
pub fn new_cell(config: RestApiConfig) -> ConfigCell {
    Arc::new(RwLock::new(Arc::new(config)))
}

// Routed calls include engine metadata such as `_caller_worker_id`.
// The payload never controls which configuration entry is returned.
#[derive(serde::Deserialize, schemars::JsonSchema)]
struct ConfigurationIdentityRequest {}

#[derive(serde::Serialize, schemars::JsonSchema)]
struct ConfigurationIdentityResponse {
    id: String,
}

/// What the restricted webhook listener is actually doing in this process.
#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
pub struct WebhookListenerStatus {
    /// The listener this process has bound: the last successfully applied
    /// configuration (a failed bind keeps the previous one). None when the
    /// listener is off or the server is stopped.
    pub applied: Option<crate::config::WebhookListenerConfig>,
    /// Last configuration reload failure, e.g. the port is already in use;
    /// cleared by the next successful reload.
    pub last_reload_error: Option<String>,
}

/// Internal `http::webhook-listener::status`: the bound listener and the last
/// reload error, so callers can tell a saved configuration from a working
/// listener. Exposes nothing else of the configuration.
pub fn register_listener_status(
    iii: &Arc<IIIClient>,
    cell: ConfigCell,
    hot_router: HotRouter,
    apply_lock: ApplyLock,
) {
    iii.register_function(
        "http::webhook-listener::status",
        RegisterFunction::new_async(move |_request: ConfigurationIdentityRequest| {
            let (cell, hot_router, apply_lock) =
                (cell.clone(), hot_router.clone(), apply_lock.clone());
            async move {
                // Waits for an in-flight reload, then reports its outcome.
                let reload = apply_lock.lock().await;
                // The port actually bound (differs from the configured one for
                // an ephemeral port 0); the host is the applied configuration's.
                let bound = match &hot_router.webhook {
                    Some(webhook) => webhook
                        .control
                        .lock()
                        .await
                        .fx::<Read<BoundListeners>>()
                        .as_ref()
                        .map(|c| c.local_addr),
                    None => None,
                };
                let applied = match (bound, cell.read().await.webhook_listener.clone()) {
                    (Some(addr), Some(configured)) => Some(crate::config::WebhookListenerConfig {
                        host: configured.host,
                        port: addr.port(),
                    }),
                    _ => None,
                };
                Ok::<_, Error>(WebhookListenerStatus {
                    applied,
                    last_reload_error: reload.last_error.clone(),
                })
            }
        })
        .description("Internal: the restricted webhook listener this process has actually bound and the last reload error.")
        .metadata(json!({ "internal": true })),
    );
}

/// Where the public HTTP server listens in this process.
#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
pub struct HttpStatus {
    /// The bound interface (`0.0.0.0` serves every network interface). None
    /// while the server is stopped.
    pub host: Option<String>,
    /// The bound port (the OS-assigned one for port 0). None while stopped.
    pub port: Option<u16>,
    /// The base URL to open from this machine, e.g. `http://127.0.0.1:3111`:
    /// loopback when the server listens on every interface.
    pub url: Option<String>,
    /// Last configuration reload failure, e.g. the port is already in use;
    /// cleared by the next successful reload.
    pub last_reload_error: Option<String>,
}

/// The base URL a local client opens for a server bound to `addr`.
pub fn local_url(addr: std::net::SocketAddr) -> String {
    let host = match addr.ip() {
        ip if ip.is_unspecified() && ip.is_ipv4() => "127.0.0.1".to_string(),
        ip if ip.is_unspecified() => "[::1]".to_string(),
        std::net::IpAddr::V6(ip) => format!("[{ip}]"),
        ip => ip.to_string(),
    };
    format!("http://{host}:{}", addr.port())
}

/// `http::status`: where the public server actually listens, so agents and
/// UIs build page URLs from it instead of assuming port 3111. Read-only;
/// exposes nothing else of the configuration.
pub fn register_status(iii: &Arc<IIIClient>, control: ServerControlCell, apply_lock: ApplyLock) {
    iii.register_function(
        "http::status",
        RegisterFunction::new_async(move |_request: ConfigurationIdentityRequest| {
            let (control, apply_lock) = (control.clone(), apply_lock.clone());
            async move {
                // Waits for an in-flight reload, then reports its outcome.
                let reload = apply_lock.lock().await;
                let bound = control
                    .lock()
                    .await
                    .fx::<Read<BoundListeners>>()
                    .as_ref()
                    .map(|c| c.local_addr);
                Ok::<_, Error>(HttpStatus {
                    host: bound.map(|addr| addr.ip().to_string()),
                    port: bound.map(|addr| addr.port()),
                    url: bound.map(local_url),
                    last_reload_error: reload.last_error.clone(),
                })
            }
        })
        .description(
            "Where the public HTTP server listens: its host, its port and the base URL to open from \
             this machine (for example http://127.0.0.1:3111). Read-only; use it instead of \
             assuming port 3111.",
        ),
    );
}

/// Register the `http` configuration entry: schema + metadata refresh on every
/// boot; `initial_value` (the `--config` seed, or built-in defaults) is included
/// only when nothing is stored yet, so runtime edits survive restarts.
pub async fn register_config(iii: &IIIClient, seed: Option<&RestApiConfig>) -> Result<(), String> {
    iii.register_function(
        "http::configuration-id",
        RegisterFunction::new(|_request: ConfigurationIdentityRequest| {
            Ok::<_, Error>(ConfigurationIdentityResponse {
                id: config_id().to_string(),
            })
        })
        .description("Returns this HTTP instance's configuration entry ID, without its value.")
        .metadata(json!({ "internal": true })),
    );
    let mut payload = json!({
        "id": config_id(),
        "name": "HTTP",
        "description": "How the HTTP server listens and responds.",
        "schema": RestApiConfig::json_schema(),
        "metadata": { "ui_form": DEFAULT_CONFIG_ID },
    });
    // The candidate (seed, else the built-in default) is forwarded
    // unconditionally: `configuration::ensure` installs it atomically ONLY
    // against an absent/null entry, so a stored operator/Compose override
    // (even `false`/`0`/`""`) is preserved without a client-side
    // read-then-register race.
    let seed = seed.cloned().unwrap_or_default().normalized();
    payload["initial_value"] = seed.to_json();
    initialization::ensure_with(payload, |function, payload| {
        // `ensure`, or `get` then `register` on an engine without it.
        call_configuration_with_retry(iii, function, payload, CONFIG_BUS_TIMEOUT_MS)
            .fx::<Call<ConfigurationEnsure>>()
            .fx::<Call<ConfigurationGet>>()
            .fx::<Call<ConfigurationRegister>>()
    })
    .await
}

/// Read the live configuration value. A missing/null value falls back to the
/// built-in default; a malformed stored value is an error so callers keep their
/// previous config.
pub async fn fetch_config(iii: &IIIClient) -> Result<RestApiConfig, String> {
    match try_get_config_value(iii).await? {
        Some(value) if !value.is_null() => RestApiConfig::from_json(&value),
        _ => {
            tracing::info!(
                "no `{config_entry}` configuration value stored; using built-in default",
                config_entry = config_id()
            );
            Ok(RestApiConfig::default())
        }
    }
}

#[path = "../../crates/config-client/src/initialization.rs"]
mod initialization;

/// Return absence only for the entry's NOT_FOUND code; service failures remain errors.
async fn try_get_config_value(iii: &IIIClient) -> Result<Option<Value>, String> {
    match call_configuration_with_retry(
        iii,
        "configuration::get",
        json!({ "id": config_id() }),
        CONFIG_BUS_TIMEOUT_MS,
    )
    .await
    {
        Ok(resp) => Ok(resp.get("value").cloned()),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Swap the live config snapshot. Returns false when the candidate is rejected
/// (then the previous config is kept). Used on the same-address path; the
/// address-change (rebind) path swaps the cell itself, after a successful bind.
pub async fn apply_config(cell: &ConfigCell, cfg: RestApiConfig) -> bool {
    if let Err(reason) = cfg.validate() {
        tracing::warn!(reason = %reason, "config reload rejected; keeping previous config");
        return false;
    }
    *cell.write().await = Arc::new(cfg);
    true
}

/// Register `http::on-config-change` and observe `configuration::on-updated`
/// with it, filtered to the `configuration:updated` events of this worker's
/// entry. The handler ignores the event and re-fetches the authoritative value
/// (the bus function is discoverable, so a caller-supplied payload must not be
/// trusted to repoint config).
///
/// `hot_router` (its `inner` is the shared router cell) rebuilds layers on a
/// same-address change and is reused to spawn a rebound server; `control` tracks
/// the currently-running server so a host/port change can replace it.
/// `apply_lock` serializes overlapping invocations of the handler (see
/// [`ApplyLock`]). The observer lives as long as the worker's connection;
/// dropping the returned handle does not dispose it.
pub fn register_config_observer(
    iii: &Arc<IIIClient>,
    cell: ConfigCell,
    hot_router: HotRouter,
    control: ServerControlCell,
    apply_lock: ApplyLock,
) -> ObserverHandle {
    let cell_for_fn = cell.clone();
    let hot_router_for_fn = hot_router.clone();
    let control_for_fn = control.clone();
    let apply_lock_for_fn = apply_lock.clone();
    let engine = iii.clone();
    iii.register_function(
        CONFIG_FN_ID,
        RegisterFunction::new_async(move |_payload: ConfigChangeRequest| {
            let cell = cell_for_fn.clone();
            let hot_router = hot_router_for_fn.clone();
            let control = control_for_fn.clone();
            let apply_lock = apply_lock_for_fn.clone();
            let engine = engine.clone();
            async move {
                on_config_change(&engine, &cell, &hot_router, &control, &apply_lock).await;
                Ok::<_, Error>(ConfigChangeAck { ok: true })
            }
        })
        .description("Internal: reload http configuration from the authoritative store on change.")
        .metadata(json!({ "internal": true })),
    );

    iii.observe(
        Source::function(CONFIG_UPDATED_FN)
            .filters(config_updated_filters(config_id()))
            .capture([Capture::Output]),
        CONFIG_FN_ID,
    )
}

/// Selects the `configuration:updated` events of the entry `id`.
fn config_updated_filters(id: &str) -> Value {
    json!({
        "input.id": { "$eq": id },
        "input.event_type": { "$eq": "configuration:updated" },
    })
}

async fn on_config_change(
    iii: &IIIClient,
    cell: &ConfigCell,
    hot_router: &HotRouter,
    control: &ServerControlCell,
    apply_lock: &ApplyLock,
) {
    // Serialize the whole re-fetch -> validate -> swap-cell -> (rebuild_layers
    // | rebind) sequence: the SDK dispatches each invocation via `tokio::spawn`,
    // so two `configuration:updated` events can run this function concurrently.
    // Without this, two overlapping edits could interleave their cell/server
    // mutations, leaving the config cell disagreeing with the actually-bound
    // listener. Held for the whole function body; `on_config_change` is the
    // only acquirer, so this never nests.
    let mut guard = apply_lock.lock().await;

    let cfg = match fetch_config(iii).await {
        Ok(cfg) => cfg,
        Err(e) => {
            tracing::error!(error = %e, "config-change: fetch failed; keeping previous config");
            guard.last_error = Some(format!("configuration fetch failed: {e}"));
            return;
        }
    };

    guard.last_error = match reload_listeners(cell, hot_router, control, cfg).await {
        Ok(()) => None,
        Err(e) => {
            tracing::error!(error = %e, "http reload failed; keeping previous config and listeners");
            Some(e.to_string())
        }
    };
}

/// Transactionally prepare both binds before changing live configuration.
/// Caller holds ApplyLock (also acquired by shutdown). A stopped normal
/// listener is terminal: late configuration events must never resurrect it.
async fn reload_listeners(
    cell: &ConfigCell,
    hot_router: &HotRouter,
    control: &ServerControlCell,
    cfg: RestApiConfig,
) -> anyhow::Result<()> {
    cfg.validate().map_err(anyhow::Error::msg)?;
    if control.lock().await.is_none() {
        return Ok(());
    }
    let previous = cell.read().await.clone();
    // A requested port the live listener already holds (it fell back onto it
    // earlier) keeps that listener: binding again would fall back past it.
    let live_port = control
        .lock()
        .await
        .as_ref()
        .map(|server| server.local_addr.port());
    let already_serving = previous.host == cfg.host && cfg.port != 0 && live_port == Some(cfg.port);
    let normal_changed =
        (previous.host != cfg.host || previous.port != cfg.port) && !already_serving;
    let webhook_changed = previous.webhook_listener != cfg.webhook_listener;
    let normal_listener = if normal_changed {
        Some(
            crate::server::bind_in_range(
                &cfg.host,
                cfg.port,
                cfg.port_up_to,
                &crate::server::fallback_skips(&cfg),
            )
            .await?,
        )
    } else {
        None
    };
    let webhook_listener = if webhook_changed {
        match &cfg.webhook_listener {
            Some(binding) => Some(TcpListener::bind((binding.host.as_str(), binding.port)).await?),
            None => None,
        }
    } else {
        None
    };

    // All fallible work succeeded. Both listeners use this same router cell,
    // registry and configuration, but immutable listener-specific admission.
    server::rebuild_layers(&hot_router.inner, &cfg).await;
    *cell.write().await = Arc::new(cfg);
    let old_normal = if let Some(listener) = normal_listener {
        control
            .lock()
            .await
            .replace(server::spawn_server(listener, hot_router.clone()))
    } else {
        None
    };
    let old_webhook = if webhook_changed {
        if let Some(webhook) = &hot_router.webhook {
            let next = webhook_listener
                .map(|listener| server::spawn_server(listener, webhook.hot_router.clone()));
            std::mem::replace(&mut *webhook.control.lock().await, next)
        } else {
            None
        }
    } else {
        None
    };
    let stop = |old| async move {
        if let Some(old) = old {
            server::stop_server(old).await;
        }
    };
    tokio::join!(stop(old_normal), stop(old_webhook));
    tracing::info!(
        normal_changed,
        webhook_changed,
        "http configuration and listeners reloaded"
    );
    Ok(())
}

async fn call_configuration_with_retry(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, String> {
    let mut last_err = String::new();
    for attempt in 1..=CONFIG_RETRIES {
        match iii
            .call(
                CallRequest {
                    function_id: function_id.to_string(),
                    payload: payload.clone(),
                    action: None,
                    timeout_ms: Some(timeout_ms),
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

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct ConfigChangeAck {
    pub ok: bool,
}

#[derive(Debug, Default, Clone, serde::Deserialize, schemars::JsonSchema)]
pub struct ConfigChangeRequest {}

/// `true` only when the error carries the configuration worker's standalone
/// `NOT_FOUND` entry code, identified by the outermost `remote error (<code>)` envelope code rather than a substring or token scan of the message, so
/// a compound code such as `RESOURCE_NOT_FOUND`/`STATEMENT_NOT_FOUND` or the
/// engine's lowercase missing-FUNCTION code `function_not_found` still
/// propagates as a failure instead of being read as "nothing stored yet".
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

#[cfg(test)]
mod tests {
    #[test]
    fn local_url_uses_loopback_for_every_interface() {
        assert_eq!(
            super::local_url("0.0.0.0:3111".parse().unwrap()),
            "http://127.0.0.1:3111"
        );
        assert_eq!(
            super::local_url("127.0.0.1:3137".parse().unwrap()),
            "http://127.0.0.1:3137"
        );
        assert_eq!(
            super::local_url("[::]:3111".parse().unwrap()),
            "http://[::1]:3111"
        );
        assert_eq!(
            super::local_url("192.168.0.2:80".parse().unwrap()),
            "http://192.168.0.2:80"
        );
    }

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

    /// HTTP identity discovery accepts engine metadata without changing the selected entry.
    #[test]
    fn configuration_identity_accepts_engine_caller_metadata() {
        for payload in [
            serde_json::json!({}),
            serde_json::json!({
                "_caller_worker_id": "00000000-0000-4000-8000-000000000002"
            }),
        ] {
            serde_json::from_value::<super::ConfigurationIdentityRequest>(payload)
                .expect("routed identity requests accept engine metadata");
        }
    }

    use super::*;
    use crate::config::MiddlewareConfig;

    fn cell(cfg: RestApiConfig) -> ConfigCell {
        new_cell(cfg)
    }

    #[test]
    fn config_observer_selects_this_entrys_updates() {
        assert_eq!(
            config_updated_filters("http"),
            serde_json::json!({
                "input.id": { "$eq": "http" },
                "input.event_type": { "$eq": "configuration:updated" },
            })
        );
    }

    #[tokio::test]
    async fn apply_config_swaps_hot_fields() {
        let c = cell(RestApiConfig::default());
        let next = RestApiConfig {
            default_timeout: 1234,
            middleware: vec![MiddlewareConfig {
                function_id: "mw::block".into(),
                phase: "preHandler".into(),
                priority: 0,
            }],
            ..RestApiConfig::default()
        };
        assert!(apply_config(&c, next).await);
        let snap = c.read().await.clone();
        assert_eq!(snap.default_timeout, 1234);
        assert_eq!(snap.middleware.len(), 1);
        assert_eq!(snap.middleware[0].function_id, "mw::block");
    }
}
