//! Integration with the `configuration` worker — register the schema, fetch
//! the authoritative value at boot, and hot-reload it when it changes. Mirrors
//! the Tier-1 `ConfigCell + targeted rebuild` pattern of
//! [`approval-gate`](../../approval-gate/src/configuration.rs) /
//! [`context-manager`](../../context-manager/src/configuration.rs).
//!
//! `configuration` is a REQUIRED boot dependency: a failed register/fetch
//! aborts startup. The hot-reload tier split is the proxy's one structural
//! resource — the public listener:
//!
//! - `host` / `port` change → **rebind** the listener (last-good on bind
//!   failure: keep the previous listener *and* config).
//! - everything else (`engine_url`, `rbac.*`, `middleware_function_id`,
//!   `expose_worker_internals`) → **snapshot swap**; new connections pick it
//!   up, in-flight connections keep the boundaries they were admitted under.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::config::WorkerConfig;
use crate::engine_overrides::CatalogCache;
use crate::instance::FunctionIds;
use crate::server::ServerHandle;

/// Hot-swappable config snapshot shared with every connection. The
/// `Arc<RwLock<Arc<WorkerConfig>>>` shape lets an upgrade take a `read().await`
/// and cheaply `clone()` the inner `Arc` out without holding the lock, while a
/// reload whole-snapshot replaces the inner `Arc` under the write lock.
pub type ConfigCell = Arc<RwLock<Arc<WorkerConfig>>>;

pub const DEFAULT_CONFIG_ID: &str = "rbac-proxy";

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
/// The configuration worker's change event.
const CONFIG_UPDATED_SOURCE: &str = "configuration::on-updated";
/// The engine's function-set change event.
const FUNCTIONS_CHANGED_SOURCE: &str = "engine::on-functions-changed";
const CONFIG_RETRIES: u32 = 3;
const CONFIG_RETRY_BACKOFF_MS: u64 = 250;

/// A config load/refresh failure for logs and fatal errors: the schema
/// validator quotes the offending value (`"<url>" does not match ...`) and the
/// engine passes it back, so a `SCHEMA_INVALID` failure is reduced to its
/// code. Other failures (an unexpandable variable, say) keep their message.
pub fn config_error_summary(e: &str) -> String {
    if e.contains("remote error (SCHEMA_INVALID)") {
        "the stored configuration was refused (code SCHEMA_INVALID)".to_string()
    } else {
        e.to_string()
    }
}

/// Register the schema without replacing a stored value. When absent, use the
/// optional seed or the defaults, neither with an `engine_url` unless the seed
/// file set one: the upstream is resolved at every load.
pub async fn register_config(iii: &IIIClient, seed: Option<Value>) -> Result<(), String> {
    let mut payload = json!({
        "id": config_id(),
        "name": "RBAC Proxy",
        "description": "Who can reach the engine and which functions.",
        "schema": WorkerConfig::json_schema(),
        "metadata": { "ui_form": DEFAULT_CONFIG_ID },
    });
    // A seed initializes an absent entry; it never replaces a Compose override.
    payload["initial_value"] = seed.unwrap_or_else(|| WorkerConfig::default().to_seed_json());
    ensure_configuration(iii, payload).await
}

/// Read the live `rbac-proxy` configuration (env-expanded by the configuration
/// worker — `from_json` does NOT re-expand).
pub async fn fetch_config(
    iii: &IIIClient,
    default_engine_url: &str,
) -> Result<WorkerConfig, String> {
    fetch_config_sourced(iii, default_engine_url)
        .await
        .map(|(cfg, _)| cfg)
}

/// [`fetch_config`], also saying whether `engine_url` came from the stored
/// configuration (`true`) or from `default_engine_url` (`false`).
pub async fn fetch_config_sourced(
    iii: &IIIClient,
    default_engine_url: &str,
) -> Result<(WorkerConfig, bool), String> {
    let value = get_config_value(iii).await?;
    if value.is_null() {
        tracing::info!("no configuration value found; using built-in default configuration");
        return Ok((default_config(default_engine_url), false));
    }
    let configured = crate::config::engine_url_is_set(value.get("engine_url"));
    WorkerConfig::from_json_with(&value, default_engine_url).map(|cfg| (cfg, configured))
}

/// The built-in default, with `engine_url` defaulted to the control
/// connection's URL (spec: the data plane defaults to the same engine the
/// control connection used; a config override fronts a different engine).
fn default_config(default_engine_url: &str) -> WorkerConfig {
    WorkerConfig {
        engine_url: default_engine_url.to_string(),
        ..WorkerConfig::default()
    }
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

#[path = "../../crates/config-client/src/initialization.rs"]
mod initialization;

/// Initialize atomically when supported, otherwise use the warned legacy path.
async fn ensure_configuration(iii: &IIIClient, payload: serde_json::Value) -> Result<(), String> {
    initialization::ensure_with(payload, |function, payload| {
        call_configuration_with_retry(iii, function, payload)
    })
    .await
}

async fn get_config_value(iii: &IIIClient) -> Result<Value, String> {
    try_get_config_value(iii).await?.ok_or_else(|| {
        format!(
            "configuration `{config_entry}` not found",
            config_entry = config_id()
        )
    })
}

/// `Ok(None)` when the entry does not exist. Engine missing-entry codes vary in
/// case, so match case-insensitively.
async fn try_get_config_value(iii: &IIIClient) -> Result<Option<Value>, String> {
    match call_configuration_with_retry(iii, "configuration::get", json!({ "id": config_id() }))
        .await
    {
        Ok(resp) => Ok(resp.get("value").cloned()),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Bumped on every applied configuration; long-lived relays watch it.
static CONFIG_REVISION: std::sync::LazyLock<tokio::sync::watch::Sender<u64>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::channel(0).0);

/// A receiver that wakes on every applied configuration.
pub fn config_changes() -> tokio::sync::watch::Receiver<u64> {
    CONFIG_REVISION.subscribe()
}

/// Swap the config snapshot under the write lock.
pub async fn apply_config(cell: &ConfigCell, cfg: WorkerConfig) {
    if let Some(warning) = crate::endpoints::endpoints_warning(cfg.rbac.expose_endpoints.as_deref())
    {
        tracing::warn!("{warning}");
    }
    crate::rbac::warn_auth_conflict(&cfg.rbac);
    *cell.write().await = Arc::new(cfg);
    crate::endpoints::REFUSALS.reset();
    CONFIG_REVISION.send_modify(|revision| *revision += 1);
}

/// What `rbac-proxy::on-config-change` receives: the
/// `configuration::on-updated` event, delivered as output. The handler
/// re-fetches the authoritative config and ignores this advisory id.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct OnConfigChangeEvent {
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
pub struct OnConfigChangeResponse {
    pub ok: bool,
    pub applied_config: WorkerConfig,
    pub bound_host: String,
    pub bound_port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// This build pins a session to the auth result's `registration_namespace`.
    /// A caller that needs the pin refuses a proxy whose answer lacks it.
    pub registration_namespace: bool,
}

/// Selects the `configuration:updated` events of this worker's entry.
fn config_update_filters() -> Value {
    json!({
        "input.id": { "$eq": config_id() },
        "input.event_type": { "$eq": "configuration:updated" },
    })
}

/// Register the internal config-change handler (`ids.on_config_change`) and
/// observe `configuration::on-updated` with it, filtered to this worker's
/// entry. The
/// handler re-fetches via `configuration::get` and ignores the event, so a
/// direct call can never inject config. Registered LAST in boot so the
/// handler closes over the fully-built server handle.
///
/// Once the observer is active, the handler runs one more pass: an update
/// that landed between the boot-time fetch and the observer becoming active
/// reached no one, and would otherwise wait for the next update or a restart.
pub fn observe_config_changes(
    iii: &Arc<IIIClient>,
    cell: ConfigCell,
    server: Arc<ServerHandle>,
    default_engine_url: String,
    ids: &FunctionIds,
) {
    let cell_fn = cell.clone();
    let iii_fn = iii.clone();
    let server_fn = server.clone();
    let url_fn = default_engine_url.clone();
    iii.register_function(
        ids.on_config_change.clone(),
        RegisterFunction::new_async(move |_event: OnConfigChangeEvent| {
            let cell = cell_fn.clone();
            let iii = iii_fn.clone();
            let server = server_fn.clone();
            let url = url_fn.clone();
            async move {
                Ok::<OnConfigChangeResponse, Error>(on_config_change(&iii, &cell, &server, &url).await)
            }
        })
        .description(
            "Internal: hot-reload rbac-proxy from the authoritative configuration — rebinds the public \
             listener on a host/port change (last-good on failure), else swaps the per-connection snapshot.",
        )
        .metadata(json!({ "internal": true })),
    );

    // The observer lives as long as the control connection; dropping the
    // handle does not dispose it.
    let observer = iii.observe(
        Source::function(CONFIG_UPDATED_SOURCE)
            .filters(config_update_filters())
            .capture([Capture::Output]),
        ids.on_config_change.clone(),
    );
    let iii = iii.clone();
    tokio::spawn(async move {
        match observer.ready().await {
            Ok(()) => {
                on_config_change(&iii, &cell, &server, &default_engine_url).await;
            }
            Err(e) => tracing::warn!(
                error = %e,
                "the configuration change observer did not become active; configuration changes apply on restart"
            ),
        }
    });
}

/// Reload from the AUTHORITATIVE configuration (the event is ignored).
async fn on_config_change(
    iii: &IIIClient,
    cell: &ConfigCell,
    server: &ServerHandle,
    default_engine_url: &str,
) -> OnConfigChangeResponse {
    let _reload = server.reload.lock().await;
    let result = reload_authoritative_config(iii, cell, server, default_engine_url).await;
    if let Err(error) = &result {
        tracing::error!(error = %config_error_summary(error), "config-change: retaining previous applied config");
    }
    let (bound_host, bound_port) = server.bound_address().await;
    OnConfigChangeResponse {
        ok: result.is_ok(),
        applied_config: cell.read().await.as_ref().clone(),
        bound_host,
        bound_port,
        error: result.err().map(|e| config_error_summary(&e)),
        registration_namespace: true,
    }
}

async fn reload_authoritative_config(
    iii: &IIIClient,
    cell: &ConfigCell,
    server: &ServerHandle,
    default_engine_url: &str,
) -> Result<(), String> {
    let new = fetch_config(iii, default_engine_url).await?;
    let current = cell.read().await.clone();
    if current.requires_rebind(&new) || server.bound_address().await.1 == 0 {
        server.rebind(&new.host, new.port).await?;
    }
    apply_config(cell, new).await;
    Ok(())
}

// ---------------------------------------------------------------------------
// Catalog-cache feed — proactively invalidate the discovery catalog when the
// engine's function set changes, so a registered, re-registered or removed
// function is reflected sooner than the lazy TTL. Best-effort; the TTL is the
// backstop.
//
// The engine calls `engine::on-functions-changed` once, shortly (~100ms)
// after a burst of registrations, overwrites or removals. `CACHE_TTL` bounds
// staleness for whatever it misses.
// ---------------------------------------------------------------------------

/// What `rbac-proxy::on-functions-changed` receives: the `Observed` envelope
/// of an `engine::on-functions-changed` call, captured without its payloads
/// (`capture: []`: ids, status and timing only). The handler only
/// invalidates the cache, so it reads nothing; undeclared fields are ignored.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct FunctionsChangedEvent {
    #[serde(default)]
    pub invocation_id: Option<String>,
}

#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
pub struct FunctionsChangedAck {
    pub ok: bool,
}

/// Register the internal catalog-cache handler (`ids.on_functions_changed`)
/// and observe `engine::on-functions-changed` with it.
pub fn observe_catalog_changes(
    iii: &Arc<IIIClient>,
    catalog: Arc<CatalogCache>,
    ids: &FunctionIds,
) {
    let c = catalog.clone();
    iii.register_function(
        ids.on_functions_changed.clone(),
        RegisterFunction::new_async(move |_e: FunctionsChangedEvent| {
            let c = c.clone();
            async move {
                c.invalidate().await;
                Ok::<FunctionsChangedAck, Error>(FunctionsChangedAck { ok: true })
            }
        })
        .description(
            "Internal: invalidate the discovery catalog cache when the engine's function set changes.",
        )
        .metadata(json!({ "internal": true })),
    );

    let observer = iii.observe(
        Source::function(FUNCTIONS_CHANGED_SOURCE).capture(Vec::<Capture>::new()),
        ids.on_functions_changed.clone(),
    );
    tokio::spawn(async move {
        match observer.ready().await {
            Ok(()) => tracing::info!("observing {FUNCTIONS_CHANGED_SOURCE} for the catalog cache"),
            Err(e) => tracing::warn!(
                error = %e,
                "the {FUNCTIONS_CHANGED_SOURCE} observer did not become active; relying on the TTL refresh"
            ),
        }
    });
}

async fn call_configuration_with_retry(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, String> {
    let mut last_err = String::new();
    for attempt in 1..=CONFIG_RETRIES {
        match iii
            .call(CallRequest::new(function_id, payload.clone()).namespace("default"))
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
                    tracing::warn!(function_id, attempt, error = %config_error_summary(&last_err), "configuration RPC failed; retrying");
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

    /// Do not seed access policy after routing errors or unrelated remote failures.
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

    #[tokio::test]
    async fn apply_config_swaps_snapshot() {
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
        assert_eq!(cell.read().await.port, 49200);
        apply_config(
            &cell,
            WorkerConfig {
                port: 50001,
                ..WorkerConfig::default()
            },
        )
        .await;
        assert_eq!(cell.read().await.port, 50001);
    }

    #[tokio::test]
    async fn authoritative_reload_reports_application_and_retries_unchanged_config() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;
        let engine = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", engine.local_addr().unwrap());
        let desired = Arc::new(RwLock::new(WorkerConfig::default()));
        let desired_rpc = desired.clone();
        let rpc = tokio::spawn(async move {
            let (stream, _) = engine.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            while let Some(message) = ws.next().await {
                let Ok(Message::Text(text)) = message else {
                    continue;
                };
                let frame: Value = serde_json::from_str(&text).unwrap();
                if frame["function_id"] != "configuration::get" {
                    continue;
                }
                let result = json!({"value": desired_rpc.read().await.to_json()});
                ws.send(Message::text(json!({"type":"invocationresult","invocation_id":frame["invocation_id"],"function_id":frame["function_id"],"result":result}).to_string())).await.unwrap();
            }
        });
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        let initial = WorkerConfig {
            port: 0,
            ..WorkerConfig::default()
        };
        let cell = Arc::new(RwLock::new(Arc::new(initial.clone())));
        let server = ServerHandle::bind_and_serve(
            crate::server::ProxyState::new(cell.clone(), iii.clone()),
            "0.0.0.0",
            0,
        )
        .await
        .unwrap();
        let port = server.bound_address().await.1;
        {
            let mut cfg = desired.write().await;
            cfg.host = "203.0.113.1".to_string();
            cfg.port = port;
            cfg.rbac.auth_function_id = Some("mesh::auth".to_string());
        }
        let failed = on_config_change(&iii, &cell, &server, &url).await;
        assert!(failed.registration_namespace);
        assert!(!failed.ok);
        assert!(failed.error.is_some());
        assert_eq!(failed.applied_config, initial);
        assert_eq!(
            (failed.bound_host.as_str(), failed.bound_port),
            ("0.0.0.0", port)
        );
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        desired.write().await.host = "127.0.0.1".to_string();
        let applied = on_config_change(&iii, &cell, &server, &url).await;
        assert!(applied.registration_namespace);
        assert!(applied.ok, "{:?}", applied.error);
        assert_eq!(
            applied.applied_config.rbac.auth_function_id.as_deref(),
            Some("mesh::auth")
        );
        assert_eq!(
            (applied.bound_host.as_str(), applied.bound_port),
            ("127.0.0.1", port)
        );
        let blocker = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let next_port = blocker.local_addr().unwrap().port();
        desired.write().await.port = next_port;
        let failed = on_config_change(&iii, &cell, &server, &url).await;
        assert!(!failed.ok);
        assert_eq!(failed.applied_config, applied.applied_config);
        assert_eq!(failed.bound_port, port);
        drop(blocker);
        let recovered = on_config_change(&iii, &cell, &server, &url).await;
        assert!(recovered.ok, "{:?}", recovered.error);
        assert_eq!(recovered.applied_config.port, next_port);
        assert_eq!(recovered.bound_port, next_port);
        server.shutdown().await;
        let stopped = on_config_change(&iii, &cell, &server, &url).await;
        assert!(!stopped.ok, "reload reopened deliberately stopped server");
        assert_eq!(stopped.bound_port, 0);
        rpc.abort();
    }

    /// An instance registers its handlers under its own ids, and its
    /// observers call those ids, never the default ones.
    #[tokio::test]
    async fn an_instance_registers_and_observes_with_its_own_ids() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;
        let engine = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", engine.local_addr().unwrap());
        let frames = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let seen = frames.clone();
        let rpc = tokio::spawn(async move {
            let (stream, _) = engine.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let hello = json!({ "type": "workerregistered", "worker_id": "w",
                "features": ["observe.v1", "observe.v2", "observe.capture"] });
            ws.send(Message::text(hello.to_string())).await.unwrap();
            while let Some(Ok(message)) = ws.next().await {
                if let Message::Text(text) = message
                    && let Ok(frame) = serde_json::from_str::<Value>(&text)
                {
                    seen.lock().unwrap().push(frame);
                }
            }
        });
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig {
            port: 0,
            ..WorkerConfig::default()
        })));
        let state = crate::server::ProxyState::new(cell.clone(), iii.clone());
        let server = Arc::new(
            ServerHandle::bind_and_serve(state.clone(), "127.0.0.1", 0)
                .await
                .unwrap(),
        );
        let ids = FunctionIds::for_instance(Some("second")).unwrap();
        crate::functions::register_all(&iii, &state, &ids);
        crate::functions::register_end_sessions(&iii, &state, &ids);
        observe_catalog_changes(&iii, state.catalog.clone(), &ids);
        observe_config_changes(&iii, cell, server.clone(), url.clone(), &ids);

        // Each observer must pair its own source with this instance's handler: a swap of the two
        // targets would leave the set of targets unchanged, so compare source-to-target pairs.
        let mut expected_pairs = vec![
            (
                "engine::on-functions-changed".to_string(),
                ids.on_functions_changed.clone(),
            ),
            (
                "configuration::on-updated".to_string(),
                ids.on_config_change.clone(),
            ),
        ];
        expected_pairs.sort();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let (registered, pairs) = loop {
            let frames = frames.lock().unwrap().clone();
            let registered: Vec<String> = frames
                .iter()
                .filter(|f| f["type"] == "registerfunction")
                .filter_map(|f| f.pointer("/id").and_then(Value::as_str))
                .map(str::to_string)
                .collect();
            let pairs: Vec<(String, String)> = frames
                .iter()
                .filter(|f| f["type"] == "observe")
                .filter_map(|f| {
                    Some((
                        f.pointer("/source/function_id")?.as_str()?.to_string(),
                        f.pointer("/target/function_id")?.as_str()?.to_string(),
                    ))
                })
                .collect();
            if (registered.len() >= 4 && pairs.len() >= 2) || tokio::time::Instant::now() > deadline
            {
                break (registered, pairs);
            }
            drop(frames);
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let mut registered_sorted = registered.clone();
        registered_sorted.sort();
        let mut want = vec![
            ids.status.clone(),
            ids.end_sessions.clone(),
            ids.on_config_change.clone(),
            ids.on_functions_changed.clone(),
        ];
        want.sort();
        assert_eq!(registered_sorted, want, "registered: {registered:?}");
        let mut pairs_sorted = pairs.clone();
        pairs_sorted.sort();
        assert_eq!(pairs_sorted, expected_pairs, "observers: {pairs:?}");
        let default = FunctionIds::default();
        let targets = pairs.iter().map(|(_, target)| target);
        for id in registered.iter().chain(targets) {
            assert!(id.starts_with("rbac-proxy::second::"), "{id}");
            assert_ne!(id, &default.status);
        }
        server.shutdown().await;
        rpc.abort();
    }

    #[test]
    fn a_refused_value_is_not_in_the_logged_summary() {
        let e = "configuration::set failed after 3 attempts: remote error (SCHEMA_INVALID): \"ws://tok3n.host\" does not match \"^wss?://\"";
        let s = config_error_summary(e);
        assert_eq!(
            s,
            "the stored configuration was refused (code SCHEMA_INVALID)"
        );
        assert!(!s.contains("tok3n"));
        assert_eq!(config_error_summary("json parse: bad"), "json parse: bad");
        let kept = "remote error (EXPAND_FAILED): variable ENGINE_URL is not set";
        assert_eq!(config_error_summary(kept), kept);
    }

    #[test]
    fn the_configured_flag_follows_the_stored_value() {
        assert!(crate::config::engine_url_is_set(
            json!({"engine_url": "ws://h:1"}).get("engine_url")
        ));
        assert!(!crate::config::engine_url_is_set(
            json!({"port": 1}).get("engine_url")
        ));
    }

    #[test]
    fn default_config_uses_control_url() {
        let c = default_config("wss://remote:9000");
        assert_eq!(c.engine_url, "wss://remote:9000");
        assert_eq!(c.port, 49200); // other defaults intact
    }
}
