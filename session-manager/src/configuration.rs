//! Integration with the `configuration` worker — register the schema,
//! fetch the authoritative value at boot, and hot-reload it when it
//! changes. Mirrors [`context-manager`](../../context-manager/src/configuration.rs) /
//! [`ide`](../../ide/src/configuration.rs) /
//! [`storage`](../../storage/src/configuration.rs).
//!
//! Every field hot-reloads:
//!
//! - The `adapter` block builds the [`SessionStore`](crate::store::SessionStore)
//!   and event sink. A change to it (fs <-> bridge, a new `data_dir`, a bridge
//!   url/timeout) rebuilds a fresh [`SessionRuntime`] and swaps it in under a
//!   write lock; a failed build keeps the previous runtime (last-good) and is
//!   recorded for `session::config-status`. After a successful swap the new
//!   store's state is replayed through the `session::on-*` event functions
//!   (see [`resync`](crate::resync)) so observers stay real-time.
//! - The two list limits (`default_list_limit` / `max_list_limit`) are per-call
//!   tuning knobs. When only they change, the shared [`ConfigCell`] snapshot is
//!   swapped without rebuilding the runtime; `SessionService` reads it per
//!   `list` / `messages` call.
//!
//! Reloads are serialized by [`AppState::reload_lock`] and re-fetch the
//! authoritative value inside the lock, so overlapping `configuration:updated`
//! events converge to the latest config and a slow build from an older event
//! can never clobber a newer one.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock};

use crate::config::{StorageAdapter, WorkerConfig};
use crate::events::EventKind;
use crate::nightly::{self, Nightly};
use crate::runtime::{SessionBuildContext, SessionRuntime, build_runtime};

/// Hot-swappable config snapshot shared with `SessionService`. The
/// `Arc<RwLock<Arc<WorkerConfig>>>` shape lets a handler take a
/// `read().await` and `clone()` the inner `Arc` out (a cheap refcount bump)
/// without holding the lock across its work, while a reload whole-snapshot
/// replaces the inner `Arc` under the write lock.
pub type ConfigCell = Arc<RwLock<Arc<WorkerConfig>>>;

pub const DEFAULT_CONFIG_ID: &str = "session-manager";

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
const CONFIG_FN_ID: &str = "session::on-config-change";
/// The configuration worker's change event, observed by
/// [`register_config_observer`].
const CONFIG_ON_UPDATED_FN: &str = "configuration::on-updated";
const CONFIG_STATUS_FN_ID: &str = "session::config-status";
const CONFIG_TIMEOUT_MS: u64 = 5_000;
const CONFIG_RETRIES: u32 = 3;
/// Base backoff between configuration RPC retries; multiplied by the attempt
/// number for a linear backoff (250ms, 500ms, …).
const CONFIG_RETRY_BACKOFF_MS: u64 = 250;

/// Shared worker state the function handlers and the config-change handler read.
/// `runtime` is the live, swappable storage + event plumbing; the rest is the
/// machinery to rebuild it on a config change.
#[derive(Clone)]
pub struct AppState {
    /// The live runtime. Handlers clone the `service` / `sink` out per call; the
    /// reload path swaps a freshly-built runtime in under the write lock.
    pub runtime: Arc<RwLock<SessionRuntime>>,
    /// Boot-time wiring `build_runtime` reuses on every rebuild (engine handle,
    /// shared config snapshot).
    pub ctx: Arc<SessionBuildContext>,
    /// Serializes reloads: held across the authoritative fetch + build + swap so
    /// an older event's slow build can never clobber a newer applied config.
    pub reload_lock: Arc<Mutex<()>>,
    /// Last hot-reload outcome, exposed via `session::config-status`.
    pub reload_status: Arc<RwLock<ReloadStatus>>,
    /// The nightly clean-up's observer, there while its setting is on.
    pub nightly: Arc<Nightly>,
}

impl AppState {
    /// Wrap a freshly-built runtime + its build context into shared state.
    pub fn new(runtime: SessionRuntime, ctx: Arc<SessionBuildContext>) -> Self {
        Self {
            runtime: Arc::new(RwLock::new(runtime)),
            ctx,
            reload_lock: Arc::new(Mutex::new(())),
            reload_status: Arc::new(RwLock::new(ReloadStatus::default())),
            nightly: Arc::new(Nightly::default()),
        }
    }
}

/// Outcome of the most recent hot-reload attempt, exposed via
/// `session::config-status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReloadOutcome {
    /// The live runtime reflects the most recent configuration the worker loaded.
    Applied,
    /// The most recent `configuration:updated` delivered a value the worker could
    /// NOT build (e.g. an unreadable `data_dir` or a self-referential bridge
    /// url); the previous runtime is still active and the central store has
    /// DIVERGED from what this worker is running.
    Rejected,
}

/// Operator-visible hot-reload status. `rejected_reloads > 0` (or
/// `last_outcome == Rejected`) means a stored config was refused and the worker
/// is running an older adapter than the central store — actionable divergence.
#[derive(Clone, Debug, serde::Serialize, schemars::JsonSchema)]
pub struct ReloadStatus {
    pub last_outcome: ReloadOutcome,
    /// Build error from the most recent rejected reload (why it was refused).
    pub last_error: Option<String>,
    /// Cumulative count of rejected reloads since boot (never reset).
    pub rejected_reloads: u64,
}

impl Default for ReloadStatus {
    fn default() -> Self {
        // The initial runtime is built from a validated config at boot.
        Self {
            last_outcome: ReloadOutcome::Applied,
            last_error: None,
            rejected_reloads: 0,
        }
    }
}

impl ReloadStatus {
    fn record_applied(&mut self) {
        self.last_outcome = ReloadOutcome::Applied;
        self.last_error = None;
    }

    fn record_rejected(&mut self, err: String) {
        self.last_outcome = ReloadOutcome::Rejected;
        self.last_error = Some(err);
        self.rejected_reloads = self.rejected_reloads.saturating_add(1);
    }
}

/// Register the schema. The optional seed or built-in default is installed
/// only when no stored value exists; live configuration always takes precedence.
pub async fn register_config(iii: &IIIClient, seed: Option<&WorkerConfig>) -> Result<(), String> {
    let mut payload = json!({
        "id": config_id(),
        "name": "Session Manager",
        "description": "Where chats are stored.",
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

#[path = "../../crates/config-client/src/initialization.rs"]
mod initialization;

/// Initialize atomically when supported, otherwise use the warned legacy path.
pub(crate) async fn ensure_configuration(
    iii: &IIIClient,
    payload: serde_json::Value,
) -> Result<(), String> {
    initialization::ensure_with(payload, |function, payload| {
        call_configuration_with_retry(iii, function, payload)
    })
    .await
}

/// Read the live `session-manager` configuration (env-expanded by the
/// configuration worker — `from_json` does NOT re-expand).
pub async fn fetch_config(iii: &IIIClient) -> Result<WorkerConfig, String> {
    let value = get_config_value(iii).await?;
    if value.is_null() {
        tracing::info!("no configuration value found; using built-in default configuration");
        return Ok(WorkerConfig::default());
    }
    WorkerConfig::from_json(&value)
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
    try_get_config_value(iii).await?.ok_or_else(|| {
        format!(
            "configuration `{config_entry}` not found",
            config_entry = config_id()
        )
    })
}

/// Returns `Ok(None)` when the entry does not exist. The engine's
/// missing-entry code is the uppercase `NOT_FOUND`; match it case-SENSITIVELY so a
/// service/transport failure (`function_not_found`/`statement_not_found`)
/// propagates as an error instead of seeding over a stored value.
async fn try_get_config_value(iii: &IIIClient) -> Result<Option<Value>, String> {
    match call_configuration_with_retry(iii, "configuration::get", json!({ "id": config_id() }))
        .await
    {
        Ok(resp) => Ok(resp.get("value").cloned()),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Apply a freshly-fetched config to the live runtime.
///
/// When only the list limits changed (the `adapter` is identical), swaps the
/// shared snapshot the service reads per call — no store/sink rebuild. When the
/// adapter changed, builds a new [`SessionRuntime`] (a failed build returns
/// `Err` and leaves the running runtime untouched), swaps it in, then replays
/// the new store's state through the `session::on-*` event functions so
/// observers stay live; the previous bridge relay and connection, if any, are
/// retired afterward.
///
/// MUST only be called from [`reload_serialized`] (i.e. while holding
/// `reload_lock`): the build happens before the swap, so an unserialized caller
/// could let a slow older build clobber a newer applied config.
pub async fn apply_runtime(state: &AppState, cfg: WorkerConfig) -> Result<(), String> {
    let adapter_changed = {
        let rt = state.runtime.read().await;
        rt.config.boot_signature() != cfg.boot_signature()
    };

    if !adapter_changed {
        // List-limit-only change: swap the shared snapshot the live service
        // reads per call. No store/sink rebuild, no resync.
        let next = Arc::new(cfg);
        *state.ctx.config_cell.write().await = next.clone();
        let mut rt = state.runtime.write().await;
        // The fs index cache budget is outside the signature: it changes
        // on the live store, never through a second one over the same files.
        if let (StorageAdapter::Fs(fs_cfg), Some(fs_store)) = (&next.adapter, &rt.fs_store) {
            fs_store.set_index_cache_bytes(fs_cfg.index_cache_bytes());
        }
        rt.config = next;
        tracing::info!("session-manager list limits reloaded (adapter unchanged)");
        return Ok(());
    }

    // Adapter changed: build the new runtime, then swap it in.
    let new_runtime = build_runtime(&cfg, &state.ctx)?;
    swap_runtime(state, new_runtime).await;
    Ok(())
}

/// Swap `new_runtime` in for the live one and resync the session event
/// observers: list the pre-swap sessions (for delete signalling, only while
/// `session::on-deleted` reaches anything), swap the shared config snapshot
/// and the runtime, replay the new store's state through the new local
/// emitter so open views reconcile in place, then retire the previous
/// runtime's bridge relay and connection, if any.
async fn swap_runtime(state: &AppState, new_runtime: SessionRuntime) {
    let new_store = new_runtime.store.clone();
    let new_emitter = new_runtime.local_emitter.clone();

    let old_metas = if new_emitter.wants(EventKind::Deleted) {
        let store = state.runtime.read().await.store.clone();
        store.list_metas().await.unwrap_or_else(|e| {
            tracing::warn!(
                error = %e,
                "resync: listing pre-swap sessions failed; deletions will not be signalled"
            );
            Vec::new()
        })
    } else {
        Vec::new()
    };

    // Swap the shared config snapshot first so any concurrent list call sees
    // limits consistent with the new runtime, then swap the runtime itself.
    *state.ctx.config_cell.write().await = new_runtime.config.clone();
    let old_runtime = {
        let mut guard = state.runtime.write().await;
        // The new store may be on the same folder, under another spelling: both
        // then share what `retire` would stop.
        if let Some(old) = &guard.fs_store
            && new_runtime
                .fs_store
                .as_ref()
                .is_none_or(|new| !new.shares_folder_with(old))
        {
            old.retire();
        }
        std::mem::replace(&mut *guard, new_runtime)
    };

    match crate::resync::resync_observers(&old_metas, new_store.as_ref(), new_emitter.as_ref())
        .await
    {
        Ok(stats) => tracing::info!(
            sessions = stats.sessions,
            entries = stats.entries,
            deleted = stats.deleted,
            events = stats.events,
            "adapter hot-reloaded; replayed store state to observers"
        ),
        Err(e) => tracing::warn!(
            error = %e,
            "adapter hot-reloaded but the observer resync failed; observers may be stale until the next mutation"
        ),
    }

    // Retire the previous bridge relay and connection (if any) after the
    // resync so any in-flight reads on it have drained.
    old_runtime.close_bridge().await;
    drop(old_runtime);
}

/// Run a config reload under the serialized reload lock. The `fetch` future is
/// awaited INSIDE the lock, so overlapping `configuration:updated` events are
/// applied one at a time and each observes the latest authoritative value.
async fn reload_serialized<F, Fut>(state: &AppState, fetch: F) -> Result<ReloadOutcome, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<WorkerConfig, String>>,
{
    let _reload = state.reload_lock.lock().await;
    let cfg = match fetch().await {
        Ok(cfg) => cfg,
        Err(e) => {
            // Transient fetch failure (e.g. configuration::get timed out): the
            // authoritative value is unknown. Keep the previous runtime AND
            // surface the error so the dispatcher can retry — never ack success.
            tracing::error!(
                error = %e,
                "config-change: failed to fetch authoritative configuration; keeping previous runtime, signaling retry"
            );
            return Err(e);
        }
    };
    match apply_runtime(state, cfg).await {
        Ok(()) => {
            state.reload_status.write().await.record_applied();
            Ok(ReloadOutcome::Applied)
        }
        Err(e) => {
            // Config was fetched but is unbuildable (unreadable data_dir,
            // self-referential bridge url). Re-fetching returns the SAME value,
            // so ack + keep last-good to avoid a retry storm; the error log and
            // session::config-status surface the divergence.
            tracing::error!(
                error = %e,
                "rejected configuration change; keeping previous runtime (config could not be built)"
            );
            state.reload_status.write().await.record_rejected(e);
            Ok(ReloadOutcome::Rejected)
        }
    }
}

/// The `configuration::on-updated` event, delivered to the internal
/// `session::on-config-change` handler as output. The handler re-fetches the
/// authoritative configuration, so it reads only the (advisory) configuration
/// id; a struct (not `Value`) keeps the request schema concrete and unknown
/// fields are ignored.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct OnConfigChangeEvent {
    /// Configuration id that changed (advisory; the handler re-fetches the value).
    #[serde(default)]
    pub id: Option<String>,
}

/// Ack returned by the internal `session::on-config-change` handler.
#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
pub struct OnConfigChangeResponse {
    pub ok: bool,
}

/// Input of `session::config-status` — takes no arguments. A struct (not
/// `Value`) keeps the request schema concrete; the engine-injected
/// `_caller_worker_id` (and any other unknown field) is ignored.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct ConfigStatusRequest {}

/// Register the internal config-change handler and observe
/// `configuration::on-updated` with it, filtered to this worker's entry and to
/// `configuration:updated`. On each update the handler rebuilds and swaps the
/// runtime (or just the list limits) from the authoritative value. A second
/// observer brings every event of the clean-up's entry; the handler follows
/// that setting first. The observers stay `pending` while the configuration
/// worker's function is not registered, and live as long as the worker's
/// connection.
pub fn register_config_observer(iii: &IIIClient, state: AppState) {
    let st = state.clone();
    iii.register_function(
        CONFIG_FN_ID,
        RegisterFunction::new_async(move |_event: OnConfigChangeEvent| {
            let st = st.clone();
            async move {
                st.nightly.follow_setting(&st.ctx.iii).await;
                on_config_change(&st).await.map_err(Error::Handler)?;
                Ok::<OnConfigChangeResponse, Error>(OnConfigChangeResponse { ok: true })
            }
        })
        .description(
            "Internal: hot-reload session-manager from the authoritative configuration when it \
             changes — rebuilds the storage adapter and event plumbing on an adapter change \
             (replaying current state to the session event observers) and swaps the list \
             limits otherwise. Schedules or stops the nightly clean-up by its own setting.",
        )
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    // `configuration::*` resolves to `default` like a call; dropping the handle
    // does not dispose the observer.
    iii.observe(
        Source::function(CONFIG_ON_UPDATED_FN)
            .filters(json!({
                "input.id": { "$eq": config_id() },
                "input.event_type": { "$eq": "configuration:updated" },
            }))
            .capture([Capture::Output]),
        CONFIG_FN_ID,
    );
    iii.observe(
        Source::function(CONFIG_ON_UPDATED_FN)
            .filters(json!({ "input.id": { "$eq": nightly::setting_id() } }))
            .capture([Capture::Output]),
        CONFIG_FN_ID,
    );
}

/// Register `session::config-status`, reporting the last hot-reload outcome so
/// operators can detect when a stored config was rejected and the active
/// adapter diverged from the central store.
pub fn register_config_status(iii: &IIIClient, state: AppState) {
    let st = state.clone();
    iii.register_function(
        CONFIG_STATUS_FN_ID,
        // No-arg call: the empty `ConfigStatusRequest` tolerates the
        // engine-injected `_caller_worker_id` (serde ignores unknown fields)
        // while still emitting a concrete request schema.
        RegisterFunction::new_async(move |_req: ConfigStatusRequest| {
            let st = st.clone();
            async move {
                let status = { st.reload_status.read().await.clone() };
                Ok::<ReloadStatus, Error>(status)
            }
        })
        .description(
            "Report the last configuration hot-reload outcome: last_outcome (applied|rejected), \
             last_error, and rejected_reloads (count since boot). A rejected outcome or non-zero \
             count means a stored config was refused and the active storage adapter diverged from \
             the central store. Takes no arguments.",
        )
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
}

/// Reload from the AUTHORITATIVE configuration.
///
/// The delivered event is intentionally ignored:
/// `session::on-config-change` is a discoverable bus function, so trusting
/// `payload.new_value` would let any caller inject arbitrary config without
/// updating persisted state. Re-fetch the stored value via `configuration::get`
/// instead. The previous runtime is always kept on any failure path.
async fn on_config_change(state: &AppState) -> Result<(), String> {
    reload_serialized(state, || fetch_config(&state.ctx.iii))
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
pub(crate) mod tests {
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

    /// Missing entries and failed service lookups have different seeding outcomes.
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
    use crate::config::{BridgeBackendConfig, FsBackendConfig};
    use crate::events::recording::RecordingDeliverer;
    use crate::events::{Emitter, ON_DELETED_FN};
    use crate::store::counting::CountingStore;
    use crate::store::{FsStore, SessionStore};
    use crate::types::{SessionKind, SessionMeta, SessionStatus};

    const TEST_URL: &str = "ws://127.0.0.1:59611";

    /// Build an `AppState` over an fs runtime rooted at `data_dir`. The engine
    /// handle never connects (no live engine in unit tests); these tests only
    /// exercise the build/swap mechanics, not delivery.
    pub(crate) fn fs_state(data_dir: &std::path::Path) -> AppState {
        let iii = Arc::new(iii_sdk::register_worker(
            TEST_URL,
            iii_sdk::InitOptions::default(),
        ));
        let cfg = fs_config(data_dir);
        let config_cell: ConfigCell = Arc::new(RwLock::new(Arc::new(cfg.clone())));
        let ctx = Arc::new(SessionBuildContext {
            iii,
            local_url: TEST_URL.to_string(),
            config_cell,
        });
        let runtime = build_runtime(&cfg, &ctx).expect("build fs runtime");
        AppState::new(runtime, ctx)
    }

    pub(crate) fn fs_config(data_dir: &std::path::Path) -> WorkerConfig {
        WorkerConfig {
            adapter: StorageAdapter::Fs(FsBackendConfig {
                data_dir: data_dir.display().to_string(),
                ..FsBackendConfig::default()
            }),
            ..WorkerConfig::default()
        }
    }

    #[tokio::test]
    async fn list_limit_only_change_keeps_store() {
        let tmp = tempfile::tempdir().unwrap();
        let state = fs_state(tmp.path());
        let store_before = state.runtime.read().await.store.clone();

        let mut cfg = (*state.runtime.read().await.config).clone();
        cfg.default_list_limit += 7;
        apply_runtime(&state, cfg).await.expect("list-limit reload");

        let store_after = state.runtime.read().await.store.clone();
        assert!(
            Arc::ptr_eq(&store_before, &store_after),
            "store must NOT be rebuilt on a list-limit-only change"
        );
        assert_eq!(
            state.ctx.config_cell.read().await.default_list_limit,
            WorkerConfig::default().default_list_limit + 7,
            "the shared snapshot the service reads must reflect the new limit"
        );
    }

    /// A change of `index_cache_mb` alone keeps the store and the event
    /// plumbing: it applies to the live cache.
    #[tokio::test]
    async fn index_cache_only_change_keeps_store() {
        let tmp = tempfile::tempdir().unwrap();
        let state = fs_state(tmp.path());
        let store_before = state.runtime.read().await.store.clone();

        let mut cfg = fs_config(tmp.path());
        if let StorageAdapter::Fs(fs) = &mut cfg.adapter {
            fs.index_cache_mb = 3;
        }
        apply_runtime(&state, cfg).await.expect("budget reload");

        let store_after = state.runtime.read().await.store.clone();
        assert!(
            Arc::ptr_eq(&store_before, &store_after),
            "store must NOT be rebuilt on an index_cache_mb-only change"
        );
        let fs_store = state.runtime.read().await.fs_store.clone().unwrap();
        assert_eq!(fs_store.index_cache_budget(), 3 * 1024 * 1024);
    }

    #[tokio::test]
    async fn adapter_change_rebuilds_store() {
        let tmp1 = tempfile::tempdir().unwrap();
        let tmp2 = tempfile::tempdir().unwrap();
        let state = fs_state(tmp1.path());
        let store_before = state.runtime.read().await.store.clone();
        let fs_before = state.runtime.read().await.fs_store.clone().unwrap();

        apply_runtime(&state, fs_config(tmp2.path()))
            .await
            .expect("adapter reload");

        let store_after = state.runtime.read().await.store.clone();
        assert!(
            !Arc::ptr_eq(&store_before, &store_after),
            "store must be rebuilt on a data_dir change"
        );
        assert!(fs_before.is_retired(), "the old store must stop trimming");
        let fs_after = state.runtime.read().await.fs_store.clone().unwrap();
        assert!(!fs_after.is_retired());

        // Back, while a request still uses the first store.
        apply_runtime(&state, fs_config(tmp1.path()))
            .await
            .expect("adapter reload");
        let fs_again = state.runtime.read().await.fs_store.clone().unwrap();
        assert!(fs_again.shares_folder_with(&fs_before));
        assert!(!fs_again.is_retired(), "the folder is in use again");
    }

    // Prevents: two stores with an index each on one folder, or one that never
    // trims again, after a change of how `data_dir` is written.
    #[cfg(unix)]
    #[tokio::test]
    async fn another_spelling_of_data_dir_keeps_the_index_and_the_trims() {
        let tmp = tempfile::tempdir().unwrap();
        let link = tmp.path().join("same");
        std::os::unix::fs::symlink(tmp.path(), &link).unwrap();
        let state = fs_state(tmp.path());
        let before = state.runtime.read().await.fs_store.clone().unwrap();

        apply_runtime(&state, fs_config(&link))
            .await
            .expect("adapter reload");

        let after = state.runtime.read().await.fs_store.clone().unwrap();
        assert!(!Arc::ptr_eq(&before, &after), "the adapter was reloaded");
        assert!(after.shares_folder_with(&before));
        assert!(!after.is_retired());
    }

    fn session(session_id: &str, metadata: Option<serde_json::Value>) -> SessionMeta {
        SessionMeta {
            session_id: session_id.to_string(),
            title: "t".to_string(),
            description: "d".to_string(),
            status: SessionStatus::Idle,
            status_reason: None,
            kind: SessionKind::User,
            harness: None,
            earlier_harnesses: None,
            metadata: metadata.map(|m| m.as_object().unwrap().clone()),
            forked_from: None,
            draft: None,
            draft_attachments: None,
            created_at: 1,
            updated_at: 1,
            message_count: 0,
        }
    }

    /// An adapter change from `previous_dir` (sessions s0, with metadata, and
    /// s1) to `next_dir` (s1 alone), where the session event functions in
    /// `observed` are observed. Counts the listings of both stores and
    /// records the event-function calls.
    struct AdapterChange {
        state: AppState,
        previous: Arc<CountingStore>,
        next: Arc<CountingStore>,
        next_runtime: SessionRuntime,
        recorder: Arc<RecordingDeliverer>,
        _dirs: (tempfile::TempDir, tempfile::TempDir),
    }

    async fn adapter_change(observed: &[&'static str]) -> AdapterChange {
        let previous_dir = tempfile::tempdir().unwrap();
        let next_dir = tempfile::tempdir().unwrap();
        let state = fs_state(previous_dir.path());

        let previous = Arc::new(CountingStore::new(
            FsStore::new(previous_dir.path()).unwrap(),
        ));
        previous
            .put_meta(&session("s0", Some(json!({ "owner": "u_1" }))))
            .await
            .unwrap();
        previous.put_meta(&session("s1", None)).await.unwrap();
        state.runtime.write().await.store = previous.clone();

        let next = Arc::new(CountingStore::new(FsStore::new(next_dir.path()).unwrap()));
        next.put_meta(&session("s1", None)).await.unwrap();
        let recorder = RecordingDeliverer::observing(observed);
        let emitter = Arc::new(Emitter::feeding_bridges(recorder.clone()));
        let mut next_runtime =
            build_runtime(&fs_config(next_dir.path()), &state.ctx).expect("build fs runtime");
        next_runtime.store = next.clone();
        next_runtime.sink = emitter.clone();
        next_runtime.local_emitter = emitter;

        AdapterChange {
            state,
            previous,
            next,
            next_runtime,
            recorder,
            _dirs: (previous_dir, next_dir),
        }
    }

    /// `session::on-deleted` is observed: the adapter change lists the
    /// previous store once and calls `session::on-deleted` once, for the
    /// session the new store lacks, with that session's metadata.
    #[tokio::test]
    async fn an_observed_adapter_change_signals_the_dropped_session() {
        let change = adapter_change(&[ON_DELETED_FN]).await;
        let next_store: Arc<dyn SessionStore> = change.next.clone();

        swap_runtime(&change.state, change.next_runtime).await;

        assert!(Arc::ptr_eq(
            &change.state.runtime.read().await.store,
            &next_store
        ));
        assert_eq!(
            change.previous.reads(),
            (1, 0),
            "the previous store was listed once"
        );
        assert_eq!(
            change.next.reads(),
            (1, 0),
            "the new store's sessions were listed once and its entries never"
        );
        let seen = change.recorder.seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "{seen:#?}");
        assert_eq!(seen[0].0, ON_DELETED_FN);
        assert_eq!(seen[0].1["session_id"], "s0");
        assert_eq!(seen[0].1["session_metadata"], json!({ "owner": "u_1" }));
    }

    /// Nothing observes the session event functions, and no bridge observes
    /// the feed: an adapter change reads neither the previous store nor the
    /// new one, and calls nothing.
    #[tokio::test]
    async fn an_unobserved_adapter_change_lists_no_sessions() {
        let change = adapter_change(&[]).await;

        swap_runtime(&change.state, change.next_runtime).await;

        assert_eq!(
            change.previous.reads(),
            (0, 0),
            "the previous store was not listed"
        );
        assert_eq!(change.next.reads(), (0, 0), "the new store was not read");
        assert!(change.recorder.functions().is_empty(), "nothing was called");
    }

    #[tokio::test]
    async fn rejected_reload_keeps_previous_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let state = fs_state(tmp.path());
        let store_before = state.runtime.read().await.store.clone();

        // A bridge whose url equals the local engine would defer to itself, so
        // build_runtime rejects it — the previous runtime must survive.
        let bad = WorkerConfig {
            adapter: StorageAdapter::Bridge(BridgeBackendConfig {
                url: state.ctx.local_url.clone(),
                timeout_ms: 5000,
            }),
            ..WorkerConfig::default()
        };
        let outcome = reload_serialized(&state, || async move { Ok::<_, String>(bad) })
            .await
            .expect("reload_serialized acks even when the config is rejected");
        assert_eq!(outcome, ReloadOutcome::Rejected);

        let store_after = state.runtime.read().await.store.clone();
        assert!(
            Arc::ptr_eq(&store_before, &store_after),
            "runtime must be kept on a rejected reload"
        );
        let status = state.reload_status.read().await;
        assert_eq!(status.last_outcome, ReloadOutcome::Rejected);
        assert_eq!(status.rejected_reloads, 1);
        assert!(status.last_error.is_some());
    }
}
