//! Integration with the `configuration` worker — register the shell security
//! policy schema, fetch the live value, and hot-reload the runtime (config +
//! host fs backend) when it changes. Mirrors `database/src/configuration.rs`.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock};

use crate::code::path::PathResolver;
use crate::code::state::CodeCells;
use crate::config::ShellConfig;
use crate::fs::FsBackend;
use crate::fs::host::{HostFsBackend, HostFsConfig, IiiChannelMaker};

pub const DEFAULT_CONFIG_ID: &str = "ide";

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
const CONFIG_FN_ID: &str = "shell::on-config-change";
const CONFIG_TIMEOUT_MS: u64 = 5_000;
const CONFIG_RETRIES: u32 = 3;
/// Base backoff between configuration RPC retries; multiplied by the attempt
/// number for a linear backoff (250ms, 500ms, …).
const CONFIG_RETRY_BACKOFF_MS: u64 = 250;

/// Live runtime swapped on hot-reload. `config` and `host_backend` are always
/// built from the same `ShellConfig`, so a reader never mixes new config with
/// an old backend.
pub struct ShellRuntime {
    pub config: Arc<ShellConfig>,
    pub host_backend: Arc<dyn FsBackend>,
}

#[derive(Clone)]
pub struct AppState {
    pub runtime: Arc<RwLock<ShellRuntime>>,
    pub code_cells: Option<CodeCells>,
    pub iii: IIIClient,
    /// Serializes hot-reloads: held across the authoritative fetch + build + swap
    /// so an older event's slow build can never clobber a newer applied config.
    pub reload_lock: Arc<Mutex<()>>,
    /// Last hot-reload outcome, exposed via `shell::config-status` so operators
    /// can detect when a stored config was rejected and the active policy diverged.
    pub reload_status: Arc<RwLock<ReloadStatus>>,
}

pub fn build_code_cells(cfg: &ShellConfig) -> Result<CodeCells, String> {
    let (code_cfg, resolver) = build_code_snapshot(cfg)?;
    Ok(CodeCells {
        config: Arc::new(RwLock::new(code_cfg)),
        resolver: Arc::new(RwLock::new(resolver)),
        changes: Default::default(),
    })
}

fn build_code_snapshot(
    cfg: &ShellConfig,
) -> Result<
    (
        Arc<crate::code::config::CoderConfig>,
        Arc<crate::code::path::PathResolver>,
    ),
    String,
> {
    crate::path::retained::configure(&cfg.output_retention)
        .map_err(|e| format!("retained output path: {e}"))?;
    let code_cfg = Arc::new(cfg.code_resolver_config());
    let resolver = Arc::new(
        PathResolver::new(&code_cfg)
            .map_err(|e| format!("failed to build code PathResolver (coder::*): {e}"))?,
    );
    Ok((code_cfg, resolver))
}

/// Outcome of the most recent hot-reload attempt, exposed via `shell::config-status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReloadOutcome {
    /// The live runtime reflects the most recent configuration the worker loaded.
    Applied,
    /// The most recent configuration:updated delivered a value the worker could
    /// NOT build; the previous valid policy is still active and the central store
    /// has DIVERGED from what shell is enforcing.
    Rejected,
}

/// Operator-visible hot-reload status. `rejected_reloads > 0` (or
/// `last_outcome == Rejected`) means a stored config was refused and shell is
/// enforcing an older policy than the central store — actionable divergence.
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

/// Validate + compile a config into the shared, immutable form handlers read.
/// Pure (no I/O), so it is unit-testable without a live engine.
pub fn prepare_config(cfg: &ShellConfig) -> Result<Arc<ShellConfig>, String> {
    let mut prepared = cfg.clone();
    prepared
        .compile_denylist()
        .map_err(|e| format!("denylist compile: {e}"))?;
    prepared
        .validate_fs_jail()
        .map_err(|e| format!("fs jail: {e}"))?;
    Ok(Arc::new(prepared))
}

/// Build the live runtime: validate the config, then build the host fs backend.
pub fn build_runtime(cfg: &ShellConfig, iii: &IIIClient) -> Result<ShellRuntime, String> {
    let config = prepare_config(cfg)?;
    crate::path::retained::configure(&config.output_retention)
        .map_err(|e| format!("retained output path: {e}"))?;
    if !config.fs.is_jailed() {
        tracing::warn!(
            "fs.host_roots is empty — host backend is unjailed; every absolute \
             path is reachable by shell::fs::* (denylist still applies)"
        );
    }
    let host_fs_cfg = Arc::new(HostFsConfig {
        host_roots: config.fs.roots(),
        max_read_bytes: config.fs.max_read_bytes,
        max_write_bytes: config.fs.max_write_bytes,
        denylist_paths: config.fs.denylist_paths.clone(),
        // D4: shell::fs honors the SAME protected globs the code surface uses,
        // so secrets are declared once (under `code.non_accessible_globs`).
        non_accessible_globs: config.code.non_accessible_globs.clone(),
        allow_special_bits: config.fs.allow_special_bits,
    });
    let chan_maker = Arc::new(IiiChannelMaker::new(iii.clone()));
    let host_backend: Arc<dyn FsBackend> = Arc::new(
        HostFsBackend::try_new(host_fs_cfg, chan_maker)
            .map_err(|e| format!("host backend init: {} ({})", e.message, e.code))?,
    );
    Ok(ShellRuntime {
        config,
        host_backend,
    })
}

/// Register the `ide` configuration schema with the configuration worker.
///
/// `initial_value` is taken from an explicit `--config` seed when given,
/// otherwise from the built-in zero-config default — so the worker boots with
/// no config file at all (database parity). Unlike database we cannot seed
/// `ShellConfig::default()`: it is intentionally unjailed/invalid, so the
/// built-in seed is `ShellConfig::seed_default()`, a bootable permissive dev
/// default.
///
/// The candidate seed is ALWAYS forwarded: `configuration::ensure` installs it
/// atomically ONLY against an entry whose persisted base is absent/null, so a
/// stored operator/Compose value (or a runtime `configuration::set`) is
/// preserved without a client-side read-then-register race. The decision is
/// the engine's, never ours: a client-side "is something stored?" probe reads
/// the ACTIVE value, which already holds the default Compose injects from
/// `config.yaml` on a fresh project's first boot. Gating the seed on that
/// probe sent no `initial_value`, so the engine persisted a null base and the
/// next boot's Compose injected that null — a crash on SCHEMA_INVALID
/// (MOT-4252).
pub async fn register_config(iii: &IIIClient, seed: Option<&ShellConfig>) -> Result<(), String> {
    iii_console_ui::register_configuration_identity(iii, "ide", config_id());
    let mut payload = json!({
        "id": config_id(),
        "name": "IDE",
        "description": "Command denylist, timeout & output caps, and the fs jail.",
        "schema": ShellConfig::json_schema(),
        "metadata": { "ui_form": DEFAULT_CONFIG_ID },
    });
    // The entry was `shell` until the worker's UI/configuration rename to
    // `ide`: a value stored there is offered as the seed so the jail and
    // denylist survive the rename. It beats a `--config` seed the way any
    // live value beats the seed once an entry exists.
    let legacy = if config_id() == DEFAULT_CONFIG_ID {
        legacy_stored_value(iii).await
    } else {
        None
    };
    let candidate = match (legacy, seed) {
        (Some(carried), _) => carried,
        (None, Some(s)) => s.clone(),
        (None, None) => ShellConfig::seed_default(),
    };
    // Validate with the SAME checks build_runtime uses (denylist regex
    // compile, fs-jail rule, host_roots/denylist reachability) BEFORE
    // persisting: a one-line typo in --config — or an unbootable built-in
    // seed — would become a persistent outage. If invalid, register the
    // schema only and let the worker fail closed with a clear error.
    match build_runtime(&candidate, iii) {
        Ok(_) => payload["initial_value"] = candidate.to_json(),
        Err(e) => tracing::error!(
            error = %e,
            "ignoring invalid config seed; not registering it as initial_value"
        ),
    }
    ensure_configuration(iii, payload).await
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

/// The configuration entry id before the rename to `ide`.
const LEGACY_CONFIG_ID: &str = "shell";

/// The value stored under the pre-rename `shell` entry, when there is one
/// that still parses. Read raw so `${VAR}` references carry over unexpanded.
async fn legacy_stored_value(iii: &IIIClient) -> Option<ShellConfig> {
    let value = match try_get_value(iii, LEGACY_CONFIG_ID, true).await {
        Ok(Some(value)) if !value.is_null() => value,
        Ok(_) => return None,
        Err(e) => {
            tracing::warn!(error = %e, "could not read the legacy `shell` configuration entry");
            return None;
        }
    };
    match ShellConfig::from_json(&value) {
        Ok(cfg) => {
            tracing::info!(
                "offering the stored `shell` configuration as the seed for `ide` (used only \
                 when `ide` has no stored value)"
            );
            Some(cfg)
        }
        Err(e) => {
            tracing::warn!(error = %e, "ignoring the legacy `shell` configuration value");
            None
        }
    }
}

/// Read the live `shell` configuration (env-expanded by the configuration worker).
pub async fn fetch_config(iii: &IIIClient) -> Result<ShellConfig, String> {
    let value = get_config_value(iii).await?;
    parse_fetched_value(value)
}

/// Parse a successfully fetched raw configuration value. Split from
/// [`fetch_config`] so `reload_serialized` can classify a PARSE failure of a
/// fetched value as `Rejected` (permanent — re-fetching returns the same
/// value) rather than a transient fetch error (retryable). Conflating the two
/// turns every removed-key stored value into a retry storm and hides the
/// divergence from `shell::config-status`.
fn parse_fetched_value(value: Value) -> Result<ShellConfig, String> {
    if value.is_null() {
        // Null means register_config did not seed (its seed_default failed
        // validation) or the stored value was nulled at runtime. Fall back to
        // the unjailed Default::default(), which build_runtime rejects: boot
        // fails closed, and a steady-state hot-reload keeps last-good rather
        // than silently widening the live jail to the /tmp seed default. Boot
        // zero-config comes from register_config seeding seed_default(), not
        // from this fallback.
        tracing::warn!(
            "configuration value is null; falling back to the built-in default, which is \
             intentionally invalid (unjailed) and is rejected by build_runtime — boot \
             fails closed, hot-reload keeps last-good"
        );
        return Ok(ShellConfig::default());
    }
    ShellConfig::from_json(&value)
}

async fn get_config_value(iii: &IIIClient) -> Result<Value, String> {
    try_get_config_value(iii, false).await?.ok_or_else(|| {
        format!(
            "configuration `{config_entry}` not found",
            config_entry = config_id()
        )
    })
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

async fn try_get_config_value(iii: &IIIClient, raw: bool) -> Result<Option<Value>, String> {
    try_get_value(iii, config_id(), raw).await
}

/// The stored value of any configuration entry: `Ok(None)` when the entry
/// (or the configuration worker) is missing, `Ok(Some(value))` otherwise.
/// Also `ui_state.rs`'s read of the legacy `shell-ui` entry at boot.
pub(crate) async fn try_get_value(
    iii: &IIIClient,
    id: &str,
    raw: bool,
) -> Result<Option<Value>, String> {
    if !raw {
        // A plain read is schema-validated, so an entry persisted as null comes
        // back SCHEMA_INVALID; get_value_with reads that as absent, not fatal.
        return initialization::get_value_with(id, |function, payload| {
            call_configuration_with_retry(iii, function, payload)
        })
        .await;
    }
    match call_configuration_with_retry(iii, "configuration::get", json!({ "id": id, "raw": raw }))
        .await
    {
        Ok(resp) => Ok(resp.get("value").cloned()),
        // `call_configuration_with_retry` flattens the structured `Error` to its
        // Display string, so we token-match the recovered message. Only the
        // configuration worker's uppercase `NOT_FOUND` entry code counts as
        // "nothing stored yet"; the engine's missing-FUNCTION code is lowercase
        // `function_not_found` and a backend lookup failure is
        // `statement_not_found`, so match case-SENSITIVELY — an absent or
        // unroutable configuration worker must surface as an error, never seed a
        // default over a stored operator/override value.
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Build a new runtime and hot-swap it. On any failure the previous runtime is
/// left untouched (last-good). A jail-widening reload succeeds but is logged.
///
/// MUST only be called from `reload_serialized` (i.e. while holding
/// `reload_lock`): the build happens before the swap, so an unserialized caller
/// could let a slow older build clobber a newer applied config (the TOCTOU this
/// module guards against). Kept private so the reload lock is the only entry point.
async fn apply_config(state: &AppState, cfg: ShellConfig) -> Result<(), String> {
    let new_runtime = build_runtime(&cfg, &state.iii)?;
    let code_snapshot = state
        .code_cells
        .as_ref()
        .and_then(|_| match build_code_snapshot(&cfg) {
            Ok(snapshot) => Some(snapshot),
            Err(e) => {
                tracing::error!(
                    error = %e,
                    "keeping last-good coder config/resolver after rejected code-surface reload"
                );
                None
            }
        });
    let mut guard = state.runtime.write().await;
    let was_jailed = guard.config.fs.is_jailed();
    let now_jailed = new_runtime.config.fs.is_jailed();
    if was_jailed && !now_jailed {
        tracing::warn!(
            "configuration change WIDENED the fs jail (host_roots cleared); the entire \
             host filesystem is now reachable through shell::fs::* (denylist still applies)"
        );
    }
    *guard = new_runtime;
    drop(guard);
    if let (Some(cells), Some((code_cfg, resolver))) = (&state.code_cells, code_snapshot) {
        *cells.resolver.write().await = resolver;
        *cells.config.write().await = code_cfg;
    }
    Ok(())
}

/// Event delivered to the internal `shell::on-config-change` handler. A struct
/// (not `Value`) keeps the request schema concrete; the handler re-fetches the
/// configuration id; unknown fields are ignored.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct OnConfigChangeEvent {
    /// Configuration id that changed (advisory; the handler re-fetches the value).
    /// Schema-only: kept to publish a typed request schema; the handler ignores it.
    #[serde(default)]
    #[allow(dead_code)]
    pub id: Option<String>,
}

/// Ack returned by the internal `shell::on-config-change` handler.
#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
pub struct OnConfigChangeResponse {
    pub ok: bool,
}

/// Register the internal config-change handler and observe
/// `configuration::on-updated` for this worker's entry. The observer lives
/// as long as the worker's connection; until the configuration worker is up
/// it stays pending, and [`reconcile`] covers what it missed.
pub fn observe_config_changes(iii: &IIIClient, state: AppState) {
    let st = state.clone();
    iii.register_function(
        CONFIG_FN_ID,
        RegisterFunction::new_async(move |_event: OnConfigChangeEvent| {
            let st = st.clone();
            async move {
                on_config_change(&st).await.map_err(Error::from)?;
                Ok::<OnConfigChangeResponse, Error>(OnConfigChangeResponse { ok: true })
            }
        })
        .description("Internal: reload the security policy + fs backend on configuration change.")
        .metadata(json!({ "internal": true })),
    );

    iii.observe(
        Source::function("configuration::on-updated")
            .filters(json!({
                "input.id": { "$eq": config_id() },
                "input.event_type": { "$eq": "configuration:updated" },
            }))
            .capture([Capture::Output]),
        CONFIG_FN_ID,
    );
}

/// Run a config reload under the serialized reload lock. The `fetch` future is
/// awaited INSIDE the lock, so overlapping `configuration:updated` events are
/// applied one at a time and each observes the latest authoritative value — a
/// slow build from an older event can never overwrite a newer applied config.
///
/// Three-way classification: a TRANSPORT failure (fetch Err) is transient —
/// surface Err so the dispatcher retries. A PARSE failure of the fetched value
/// (removed 0.7.0 keys, malformed JSON shape) is permanent — re-fetching
/// returns the same bytes — so it is `Rejected`: keep last-good, record for
/// `shell::config-status`, ack (no retry storm). An unbuildable parsed config
/// is likewise `Rejected` via `apply_config`.
async fn reload_serialized<F, Fut>(state: &AppState, fetch: F) -> Result<ReloadOutcome, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    let _reload = state.reload_lock.lock().await;
    let raw = match fetch().await {
        Ok(raw) => raw,
        Err(e) => {
            // Transient fetch failure (e.g. configuration::get timed out): the
            // authoritative value is unknown. Keep the previous runtime AND
            // surface the error so the dispatcher can retry — never ack success.
            tracing::error!(
                error = %e,
                "failed to fetch configuration on change; keeping previous runtime, signaling retry"
            );
            return Err(e);
        }
    };
    let cfg = match parse_fetched_value(raw) {
        Ok(cfg) => cfg,
        Err(e) => {
            // The value WAS fetched; it just doesn't parse (e.g. an
            // removed-key 0.6.x shape carrying removed keys). Same class as
            // unbuildable below: permanent until the store changes.
            tracing::error!(
                error = %e,
                "rejected configuration change; keeping previous runtime (not retrying — value does not parse)"
            );
            state.reload_status.write().await.record_rejected(e);
            return Ok(ReloadOutcome::Rejected);
        }
    };
    match apply_config(state, cfg).await {
        Ok(()) => {
            tracing::info!("shell runtime reloaded after configuration change");
            // Record AFTER apply_config returned so we never hold the runtime
            // and reload_status locks at the same time.
            state.reload_status.write().await.record_applied();
            Ok(ReloadOutcome::Applied)
        }
        Err(e) => {
            // Config was fetched but is unbuildable (bad denylist regex, unreachable
            // jail root, …). Re-fetching returns the SAME rejected value, so ack +
            // keep last-good to avoid a retry storm; the loud error log is the signal.
            // Record the rejection so `shell::config-status` makes the divergence
            // (active policy older than the central store) operator-visible.
            tracing::error!(
                error = %e,
                "rejected configuration change; keeping previous runtime (not retrying — config invalid)"
            );
            state.reload_status.write().await.record_rejected(e);
            // Steady-state hot-reload tolerates this (last-good); boot reconcile
            // turns it into a hard failure — see `reconcile_with`.
            Ok(ReloadOutcome::Rejected)
        }
    }
}

async fn on_config_change(state: &AppState) -> Result<(), String> {
    // SECURITY: do not trust the event payload. `shell::on-config-change` is a
    // registered (callable) function, so a direct caller could forge `new_value`
    // to hot-swap the security policy (denylist, fs jail, sandbox toggle),
    // bypassing configuration::set authorization. Always re-read the authoritative
    // value from the configuration worker and apply that — a spurious direct call
    // can at most cause a reload of the already-stored config.
    // Reloads are serialized and re-fetch inside the lock, so concurrent
    // configuration:updated events converge to the latest authoritative config
    // and a slow build from an older event cannot roll back a newer policy.
    // Steady-state: an invalid config keeps last-good (Rejected is not an error
    // here), only a transient fetch failure propagates Err for the dispatcher.
    reload_serialized(state, || get_config_value(&state.iii))
        .await
        .map(|_| ())
}

/// Re-fetch the authoritative config and apply it, serialized with any
/// observer-driven reload. Called once at boot right after the observer is
/// created to close the window between the initial fetch and the observer
/// becoming active: an update that landed in that window had no listener, and
/// this picks it up. FAIL-CLOSED: unlike a steady-state hot-reload, a rejected
/// (unbuildable) authoritative config aborts startup rather than serving the
/// stale last-good runtime, and a transient fetch failure also aborts.
pub async fn reconcile(state: &AppState) -> Result<(), String> {
    reconcile_with(state, || get_config_value(&state.iii)).await
}

/// Boot reconcile core, split from `fetch_config` so the fail-closed mapping is
/// unit-testable without a live engine.
async fn reconcile_with<F, Fut>(state: &AppState, fetch: F) -> Result<(), String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    match reload_serialized(state, fetch).await? {
        ReloadOutcome::Applied => Ok(()),
        ReloadOutcome::Rejected => Err(
            "stored `shell` configuration is invalid and could not be built; refusing to \
             start under a stale policy (fix the central config, then restart)"
                .to_string(),
        ),
    }
}

/// Shared by the config bootstrap here and `ui_state.rs`'s one-time
/// migration off the legacy `shell-ui` entry.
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

    /// Routing failures must not be mistaken for permission to seed the filesystem policy.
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
    fn build_runtime_errors_on_unreachable_host_roots() {
        // register_worker returns immediately; connect() fires a background thread
        // that silently retries but never panics or blocks this thread.
        let iii = iii_sdk::register_worker("ws://127.0.0.1:59599", iii_sdk::InitOptions::default());
        let mut cfg = ShellConfig::default();
        cfg.fs.host_roots = vec![std::path::PathBuf::from("/nonexistent/shell-jail-xyz")];
        cfg.fs.allow_unjailed = false;
        let res = build_runtime(&cfg, &iii);
        assert!(res.is_err(), "build_runtime must return Err, not panic");
    }

    #[test]
    fn prepare_config_rejects_unjailed_default() {
        let err = prepare_config(&ShellConfig::default()).expect_err("default is unsafe");
        assert!(err.contains("fs jail"));
    }

    #[test]
    fn prepare_config_accepts_seed_default() {
        // The zero-config seed must boot (unjailed, but with an explicit
        // allow_unjailed opt-in) — that is the whole point of seeding it
        // instead of Default::default(), which is unjailed WITHOUT that
        // opt-in and so refuses to boot.
        prepare_config(&ShellConfig::seed_default()).expect("seed_default boots");
    }

    /// One scripted reply of the in-process engine: a result, or a remote
    /// `(code, message)` error.
    type Reply = Result<Value, (&'static str, &'static str)>;

    /// Serve `handler` over a local websocket as the engine and return its URL
    /// plus a channel carrying every `(function_id, payload)` invocation.
    /// Fire-and-forget invocations (null id) get no reply.
    fn spawn_fake_engine(
        handler: impl Fn(&str, &Value) -> Reply + Send + 'static,
    ) -> (
        String,
        tokio::sync::mpsc::UnboundedReceiver<(String, Value)>,
    ) {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::{accept_async, tungstenite::Message};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            let registered = json!({"type": "workerregistered", "worker_id": "register-test"});
            socket
                .send(Message::Text(registered.to_string().into()))
                .await
                .unwrap();
            while let Some(Ok(message)) = socket.next().await {
                let Message::Text(text) = message else {
                    continue;
                };
                let frame: Value = serde_json::from_str(&text).unwrap();
                if frame["type"] != "invokefunction" || !frame["invocation_id"].is_string() {
                    continue;
                }
                let function_id = frame["function_id"].as_str().unwrap().to_owned();
                let data = frame["data"].clone();
                let reply = handler(&function_id, &data);
                tx.send((function_id.clone(), data)).unwrap();
                let mut response = json!({
                    "type": "invocationresult",
                    "invocation_id": frame["invocation_id"],
                    "function_id": function_id,
                });
                match reply {
                    Ok(result) => response["result"] = result,
                    Err((code, message)) => {
                        response["error"] = json!({"code": code, "message": message});
                    }
                }
                socket
                    .send(Message::Text(response.to_string().into()))
                    .await
                    .unwrap();
            }
        });
        (url, rx)
    }

    /// Run `register_config` against an in-process engine whose active value
    /// for the `ide` entry is already an object (what Compose injects from the
    /// package's shipped default on the first boot) and return the payload the
    /// worker sent to `configuration::ensure`. The fake engine's persisted base
    /// is empty, so `ensure` would seed from `initial_value` if one is sent.
    async fn ensure_payload_with_injected_active_value(seed: Option<ShellConfig>) -> Value {
        let injected = ShellConfig::seed_default().to_json();
        let (url, mut rx) = spawn_fake_engine(move |function_id, data| match function_id {
            // Raw reads see the runtime-injected active value; the
            // pre-rename `shell` entry holds nothing.
            "configuration::get" if data["id"] == LEGACY_CONFIG_ID => Ok(json!({"value": null})),
            "configuration::get" => Ok(json!({"value": injected})),
            "configuration::ensure" => Ok(json!({"action": "seeded"})),
            _ => Ok(json!({})),
        });
        let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
        register_config(&iii, seed.as_ref())
            .await
            .expect("register_config succeeds");
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some((function_id, data)) = rx.recv().await {
                if function_id == "configuration::ensure" {
                    return data;
                }
            }
            panic!("ensure was never called");
        })
        .await
        .expect("ensure was called")
    }

    /// Regression: on a fresh project the first boot found Compose's injected
    /// default through the raw active-value probe, concluded "a value is
    /// stored", and sent `ensure` no `initial_value`, so the engine persisted a
    /// null base. The next boot then read that null back and crashed with
    /// SCHEMA_INVALID. The candidate must ride along whatever the active value
    /// is: `ensure` itself only applies it against an empty base.
    #[tokio::test]
    async fn register_config_seeds_even_when_active_value_is_runtime_injected() {
        let payload = ensure_payload_with_injected_active_value(None).await;
        assert_eq!(payload["id"], config_id());
        assert_eq!(
            payload["initial_value"],
            ShellConfig::seed_default().to_json()
        );
    }

    /// Engine whose `ide` entry was persisted as `stored`. A plain get is
    /// schema-validated, so a null answers SCHEMA_INVALID; a raw get returns
    /// the stored value as is. `ensure` seeds `initial_value` over a null base.
    fn engine_with_stored_entry(
        stored: Value,
    ) -> (
        String,
        tokio::sync::mpsc::UnboundedReceiver<(String, Value)>,
    ) {
        let stored = std::sync::Mutex::new(stored);
        spawn_fake_engine(move |function_id, data| {
            let mut stored = stored.lock().unwrap();
            match function_id {
                "configuration::get" if data["id"] == LEGACY_CONFIG_ID => {
                    Ok(json!({"value": null}))
                }
                "configuration::get" if data["raw"] == true => Ok(json!({"value": *stored})),
                "configuration::get" if stored.is_null() || !stored.is_object() => {
                    Err(("SCHEMA_INVALID", "null is not of type object"))
                }
                "configuration::get" => Ok(json!({"value": *stored})),
                "configuration::ensure" => {
                    if stored.is_null() {
                        *stored = data["initial_value"].clone();
                    }
                    Ok(json!({"action": "seeded"}))
                }
                _ => Ok(json!({})),
            }
        })
    }

    /// Regression: the second boot of a fresh install found the entry
    /// persisted as null, the plain read answered SCHEMA_INVALID, and the
    /// worker exited. It must seed its default and boot.
    #[tokio::test]
    async fn boot_seeds_over_an_entry_persisted_as_null() {
        let (url, _rx) = engine_with_stored_entry(Value::Null);
        let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
        register_config(&iii, None).await.expect("register_config");
        let cfg = fetch_config(&iii).await.expect("boot read survives a null");
        assert_eq!(cfg.to_json(), ShellConfig::seed_default().to_json());
    }

    /// A plain read of a null entry is "nothing stored", not a failure.
    #[tokio::test]
    async fn plain_read_of_a_null_entry_is_absent() {
        let (url, _rx) = engine_with_stored_entry(Value::Null);
        let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
        let value = try_get_value(&iii, config_id(), false).await;
        assert_eq!(value, Ok(None));
    }

    /// A real value the schema rejects is an operator error: it must still
    /// fail closed rather than be read as "use the defaults".
    #[tokio::test]
    async fn invalid_stored_value_still_fails_the_boot_read() {
        let (url, _rx) = engine_with_stored_entry(json!("not an object"));
        let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
        let err = fetch_config(&iii)
            .await
            .expect_err("invalid value rejected");
        assert!(err.contains("SCHEMA_INVALID"), "{err}");
    }

    #[tokio::test]
    async fn register_config_forwards_the_config_seed_over_an_injected_active_value() {
        let dir = std::env::temp_dir().join("shell-register-seed-9b3c");
        std::fs::create_dir_all(&dir).unwrap();
        let mut seed = ShellConfig::default();
        seed.fs.host_roots = vec![dir];
        let payload = ensure_payload_with_injected_active_value(Some(seed.clone())).await;
        assert_eq!(payload["initial_value"], seed.to_json());
    }

    #[test]
    fn zero_config_seed_builds_unjailed_coder_cells_with_anchor_roots() {
        // The seed opts into unjailed (allow_unjailed + empty host_roots), so
        // the coder resolver runs deny-only like shell::fs::* — with the
        // narrow cwd + /tmp fallback kept as relative-path ANCHORS, not a jail.
        let cells = build_code_cells(&ShellConfig::seed_default())
            .expect("zero-config shell must expose coder functions");
        let resolver = cells.resolver.blocking_read();
        let expected_cwd = std::fs::canonicalize(".").expect("current directory exists");
        let expected_tmp = std::fs::canonicalize("/tmp").expect("/tmp exists");

        assert_eq!(resolver.roots(), &[expected_cwd, expected_tmp]);
        assert!(
            resolver.unjailed(),
            "the explicit allow_unjailed opt-in must reach the coder resolver"
        );
        assert!(
            cells.config.blocking_read().base_paths.is_empty(),
            "empty configured roots must keep using the coder-only fallback"
        );
    }

    #[test]
    fn explicit_host_roots_build_a_jailed_coder_resolver() {
        // allow_unjailed only takes effect when host_roots is EMPTY: an
        // operator who pins roots keeps the jail even with the opt-in set.
        let mut c = ShellConfig::seed_default();
        c.fs.host_roots = vec![std::path::PathBuf::from("/tmp")];
        let cells = build_code_cells(&c).expect("pinned roots build");
        assert!(
            !cells.resolver.blocking_read().unjailed(),
            "explicit host_roots must keep the coder resolver jailed"
        );
    }

    #[test]
    fn prepare_config_accepts_pinned_host_roots() {
        let mut c = ShellConfig::default();
        c.fs.host_roots = vec![std::path::PathBuf::from("/tmp/shell")];
        prepare_config(&c).expect("pinned host_roots is valid");
    }

    #[test]
    fn removed_host_root_config_is_rejected_with_hint() {
        // The removed single-root key must fail closed before serde ignores it
        // and before runtime validation reports only "host_roots is unset".
        let yaml = "fs:\n  host_root: /tmp/legacy-root\n";
        let err = ShellConfig::from_yaml(yaml).expect_err("the 0.6.x alias must be rejected");
        assert!(err.contains("removed in 0.7.0"), "{err}");
        assert!(err.contains("fs.host_roots"), "{err}");
    }

    #[test]
    fn prepare_config_rejects_bad_denylist() {
        let mut c = ShellConfig::default();
        c.fs.allow_unjailed = true;
        c.denylist_patterns = vec!["(".into()]; // invalid regex
        let err = prepare_config(&c).expect_err("bad regex rejected");
        assert!(err.contains("denylist"));
    }

    #[test]
    fn build_runtime_accepts_shipped_collect_config() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/config.collect.yaml");
        let raw = std::fs::read_to_string(path).expect("config.collect.yaml reads");
        let cfg = ShellConfig::from_yaml(&raw).expect("config.collect.yaml parses");
        let iii = iii_sdk::register_worker("ws://127.0.0.1:59598", iii_sdk::InitOptions::default());
        build_runtime(&cfg, &iii)
            .expect("config.collect.yaml must boot for CI interface collection");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_reloads_converge_to_newest_config() {
        // Guards the reload-path TOCTOU: an OLDER event with a slow fetch/build
        // must NOT clobber a NEWER applied config. Two existing jail dirs so
        // build_runtime succeeds for both; we assert the newest one wins.
        //
        // Scope: this exercises the reload_lock serialization mechanics (the
        // newer reload blocks until the older one finishes, then applies last)
        // with injected configs. It does NOT exercise the live configuration::get
        // contract — that the in-lock re-fetch returns the latest stored value is
        // a property of the configuration worker, not of this serialization.
        let dir_old = std::env::temp_dir().join("shell-reload-old-9b3c");
        let dir_new = std::env::temp_dir().join("shell-reload-new-9b3c");
        std::fs::create_dir_all(&dir_old).unwrap();
        std::fs::create_dir_all(&dir_new).unwrap();

        let iii = iii_sdk::register_worker("ws://127.0.0.1:59597", iii_sdk::InitOptions::default());
        let mut base = ShellConfig::default();
        base.fs.host_roots = vec![dir_old.clone()];
        let initial = build_runtime(&base, &iii).expect("initial runtime");
        let state = AppState {
            runtime: Arc::new(RwLock::new(initial)),
            code_cells: None,
            iii: iii.clone(),
            reload_lock: Arc::new(Mutex::new(())),
            reload_status: Arc::new(RwLock::new(ReloadStatus::default())),
        };

        let mut cfg_old = ShellConfig::default();
        cfg_old.fs.host_roots = vec![dir_old.clone()];
        let mut cfg_new = ShellConfig::default();
        cfg_new.fs.host_roots = vec![dir_new.clone()];

        // OLDER reload: acquires the reload lock first, then stalls inside the
        // (lock-held) fetch — simulating a slow build for an older event.
        let s1 = state.clone();
        let old = cfg_old.clone();
        let h1 = tokio::spawn(async move {
            let _ = reload_serialized(&s1, || async move {
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                Ok::<_, String>(old.to_json())
            })
            .await;
        });

        // Give h1 time to take the reload lock before the newer reload starts.
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;

        // NEWER reload: dispatched later, fetches immediately. With the fix it
        // blocks on the lock until the older reload finishes, then applies last.
        let s2 = state.clone();
        let new = cfg_new.clone();
        let h2 = tokio::spawn(async move {
            let _ = reload_serialized(&s2, || async move { Ok::<_, String>(new.to_json()) }).await;
        });

        h1.await.unwrap();
        h2.await.unwrap();

        let final_root = state.runtime.read().await.config.fs.host_roots.clone();
        assert_eq!(
            final_root,
            vec![dir_new],
            "newest config must win; a stale older build must not clobber it"
        );
    }

    #[tokio::test]
    async fn reload_propagates_transient_fetch_failure() {
        // A transient fetch failure (configuration::get timing out) must NOT be
        // acked: reload_serialized returns Err and the runtime is unchanged.
        let dir = std::env::temp_dir().join("shell-reload-fetchfail-9b3c");
        std::fs::create_dir_all(&dir).unwrap();
        let iii = iii_sdk::register_worker("ws://127.0.0.1:59596", iii_sdk::InitOptions::default());
        let mut base = ShellConfig::default();
        base.fs.host_roots = vec![dir.clone()];
        let state = AppState {
            runtime: Arc::new(RwLock::new(build_runtime(&base, &iii).expect("initial"))),
            code_cells: None,
            iii: iii.clone(),
            reload_lock: Arc::new(Mutex::new(())),
            reload_status: Arc::new(RwLock::new(ReloadStatus::default())),
        };
        let res = reload_serialized(&state, || async {
            Err::<Value, String>("get timed out".into())
        })
        .await;
        assert!(
            res.is_err(),
            "transient fetch failure must surface as Err, not ack success"
        );
        assert_eq!(
            state.runtime.read().await.config.fs.host_roots,
            vec![dir],
            "runtime unchanged on fetch failure"
        );
        // A transient fetch failure is NOT a config rejection: status untouched.
        {
            let s = state.reload_status.read().await;
            assert_eq!(s.last_outcome, ReloadOutcome::Applied);
            assert_eq!(s.rejected_reloads, 0);
        }
    }

    #[tokio::test]
    async fn reload_acks_and_keeps_last_good_on_invalid_config() {
        // An invalid fetched config (unjailed default, rejected by prepare_config)
        // must keep last-good AND return Ok — returning Err would retry-storm on a
        // value re-fetching cannot fix.
        let dir = std::env::temp_dir().join("shell-reload-invalid-9b3c");
        std::fs::create_dir_all(&dir).unwrap();
        let iii = iii_sdk::register_worker("ws://127.0.0.1:59595", iii_sdk::InitOptions::default());
        let mut good = ShellConfig::default();
        good.fs.host_roots = vec![dir.clone()];
        let state = AppState {
            runtime: Arc::new(RwLock::new(build_runtime(&good, &iii).expect("initial"))),
            code_cells: None,
            iii: iii.clone(),
            reload_lock: Arc::new(Mutex::new(())),
            reload_status: Arc::new(RwLock::new(ReloadStatus::default())),
        };
        // ShellConfig::default() is unjailed (empty host_roots, allow_unjailed false) → rejected by prepare_config.
        let res = reload_serialized(&state, || async {
            Ok::<_, String>(ShellConfig::default().to_json())
        })
        .await;
        assert!(
            matches!(res, Ok(ReloadOutcome::Rejected)),
            "invalid config must be acked as Rejected (no retry storm), not Err"
        );
        assert_eq!(
            state.runtime.read().await.config.fs.host_roots,
            vec![dir],
            "runtime keeps last-good on invalid config"
        );
    }

    /// A stored value that FAILS TO PARSE (e.g. a 0.6.x shape carrying the
    /// removed `inherit_env`/`allowed_env` keys) must classify the same as an
    /// unbuildable-but-parseable config: `Rejected`, keep last-good, ack (no
    /// retry storm), and record the rejection for `shell::config-status`.
    /// Before the fix this hit the transient-fetch-failure branch instead —
    /// re-fetching returns the identical bytes, so the dispatcher would retry
    /// forever against a value that can never parse.
    #[tokio::test]
    async fn reload_rejects_and_records_unparseable_stored_value() {
        let dir = std::env::temp_dir().join("shell-reload-unparseable-9b3c");
        std::fs::create_dir_all(&dir).unwrap();
        let iii = iii_sdk::register_worker("ws://127.0.0.1:59593", iii_sdk::InitOptions::default());
        let mut good = ShellConfig::default();
        good.fs.host_roots = vec![dir.clone()];
        let state = AppState {
            runtime: Arc::new(RwLock::new(build_runtime(&good, &iii).expect("initial"))),
            code_cells: None,
            iii: iii.clone(),
            reload_lock: Arc::new(Mutex::new(())),
            reload_status: Arc::new(RwLock::new(ReloadStatus::default())),
        };
        // A literal removed stored shape: fs.host_roots must fail the parse
        // path before serde drops it and runtime validation reports only
        // "host_roots is unset".
        let stale_060_shape = serde_json::json!({
            "fs": { "host_root": "/tmp/legacy-root" },
        });
        let res =
            reload_serialized(&state, || async move { Ok::<_, String>(stale_060_shape) }).await;
        assert!(
            matches!(res, Ok(ReloadOutcome::Rejected)),
            "unparseable stored value must be Rejected (permanent), not Err (transient): {res:?}"
        );
        assert_eq!(
            state.runtime.read().await.config.fs.host_roots,
            vec![dir],
            "runtime keeps last-good on an unparseable stored value"
        );
        let s = state.reload_status.read().await;
        assert_eq!(s.last_outcome, ReloadOutcome::Rejected);
        assert!(
            s.last_error
                .as_deref()
                .is_some_and(|e| e.contains("removed in 0.7.0")),
            "config-status must surface the removed-key hint: {:?}",
            s.last_error
        );
        assert_eq!(s.rejected_reloads, 1);
    }

    #[tokio::test]
    async fn reload_applies_newly_fetched_config() {
        // The reconcile primitive: a valid newly-fetched config is applied and Ok'd.
        let dir_a = std::env::temp_dir().join("shell-reload-applya-9b3c");
        let dir_b = std::env::temp_dir().join("shell-reload-applyb-9b3c");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        let iii = iii_sdk::register_worker("ws://127.0.0.1:59594", iii_sdk::InitOptions::default());
        let mut a = ShellConfig::default();
        a.fs.host_roots = vec![dir_a.clone()];
        let mut b = ShellConfig::default();
        b.fs.host_roots = vec![dir_b.clone()];
        let state = AppState {
            runtime: Arc::new(RwLock::new(build_runtime(&a, &iii).expect("initial"))),
            code_cells: None,
            iii: iii.clone(),
            reload_lock: Arc::new(Mutex::new(())),
            reload_status: Arc::new(RwLock::new(ReloadStatus::default())),
        };
        let res = reload_serialized(&state, {
            let b = b.clone();
            move || async move { Ok::<_, String>(b.to_json()) }
        })
        .await;
        assert!(matches!(res, Ok(ReloadOutcome::Applied)));
        assert_eq!(
            state.runtime.read().await.config.fs.host_roots,
            vec![dir_b],
            "reconcile/reload applies the freshly fetched config"
        );
    }

    #[tokio::test]
    async fn reload_applies_coder_config_and_resolver_cells() {
        let dir_a = std::env::temp_dir().join("shell-reload-code-a-9b3c");
        let dir_b = std::env::temp_dir().join("shell-reload-code-b-9b3c");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        std::fs::write(dir_b.join("new.txt"), "ok").unwrap();
        let iii = iii_sdk::register_worker("ws://127.0.0.1:59591", iii_sdk::InitOptions::default());
        let mut a = ShellConfig::default();
        a.fs.host_roots = vec![dir_a.clone()];
        let mut b = ShellConfig::default();
        b.fs.host_roots = vec![dir_b.clone()];
        let cells = build_code_cells(&a).expect("initial code cells");
        let state = AppState {
            runtime: Arc::new(RwLock::new(build_runtime(&a, &iii).expect("initial"))),
            code_cells: Some(cells.clone()),
            iii: iii.clone(),
            reload_lock: Arc::new(Mutex::new(())),
            reload_status: Arc::new(RwLock::new(ReloadStatus::default())),
        };

        let before = cells.resolver.read().await.clone();
        assert_eq!(before.roots(), &[std::fs::canonicalize(&dir_a).unwrap()]);

        let res = reload_serialized(&state, {
            let b = b.clone();
            move || async move { Ok::<_, String>(b.to_json()) }
        })
        .await;
        assert!(matches!(res, Ok(ReloadOutcome::Applied)));

        let after = cells.resolver.read().await.clone();
        assert_eq!(after.roots(), &[std::fs::canonicalize(&dir_b).unwrap()]);
        assert!(
            after.resolve("new.txt").is_ok(),
            "coder resolver must see the newly reloaded shell root"
        );
        assert_eq!(cells.config.read().await.base_paths, vec![dir_b]);

        // Reloading to the seed (allow_unjailed + empty host_roots) widens
        // coder to the same deny-only policy as shell::fs::*: the cwd + /tmp
        // fallback stays as relative-path anchors and the resolver reports
        // unjailed.
        let unjailed = ShellConfig::seed_default();
        let res = reload_serialized(&state, {
            let unjailed = unjailed.clone();
            move || async move { Ok::<_, String>(unjailed.to_json()) }
        })
        .await;
        assert!(matches!(res, Ok(ReloadOutcome::Applied)));

        let after = cells.resolver.read().await.clone();
        assert_eq!(
            after.roots(),
            &[
                std::fs::canonicalize(".").expect("current directory exists"),
                std::fs::canonicalize("/tmp").expect("/tmp exists"),
            ]
        );
        assert!(
            after.unjailed(),
            "seed reload must widen coder to deny-only"
        );
        assert!(cells.config.read().await.base_paths.is_empty());
    }

    #[tokio::test]
    async fn reload_status_tracks_rejection_then_recovery() {
        // Finding 2: a rejected (unbuildable) config keeps last-good but must be
        // VISIBLE — recorded as Rejected with a reason and a cumulative count;
        // a later valid reload flips back to Applied but preserves the count.
        let dir = std::env::temp_dir().join("shell-reload-status-9b3c");
        std::fs::create_dir_all(&dir).unwrap();
        let iii = iii_sdk::register_worker("ws://127.0.0.1:59592", iii_sdk::InitOptions::default());
        let mut good = ShellConfig::default();
        good.fs.host_roots = vec![dir.clone()];
        let state = AppState {
            runtime: Arc::new(RwLock::new(build_runtime(&good, &iii).expect("initial"))),
            code_cells: None,
            iii: iii.clone(),
            reload_lock: Arc::new(Mutex::new(())),
            reload_status: Arc::new(RwLock::new(ReloadStatus::default())),
        };

        // Initial status is Applied with no rejections.
        {
            let s = state.reload_status.read().await;
            assert_eq!(s.last_outcome, ReloadOutcome::Applied);
            assert_eq!(s.rejected_reloads, 0);
        }

        // A rejected (invalid: unjailed default) reload keeps last-good AND records it.
        let res = reload_serialized(&state, || async {
            Ok::<_, String>(ShellConfig::default().to_json())
        })
        .await;
        assert!(res.is_ok(), "invalid config is acked (no storm)");
        {
            let s = state.reload_status.read().await;
            assert_eq!(s.last_outcome, ReloadOutcome::Rejected);
            assert!(s.last_error.is_some());
            assert_eq!(s.rejected_reloads, 1);
        }
        // Runtime kept the previous (valid) policy.
        assert_eq!(
            state.runtime.read().await.config.fs.host_roots,
            vec![dir.clone()]
        );

        // A subsequent valid reload flips back to Applied but preserves the count.
        let mut good2 = ShellConfig::default();
        good2.fs.host_roots = vec![dir.clone()];
        let res = reload_serialized(&state, {
            let g = good2.clone();
            move || async move { Ok::<_, String>(g.to_json()) }
        })
        .await;
        assert!(res.is_ok());
        {
            let s = state.reload_status.read().await;
            assert_eq!(s.last_outcome, ReloadOutcome::Applied);
            assert_eq!(s.last_error, None);
            assert_eq!(
                s.rejected_reloads, 1,
                "cumulative rejection count is preserved across recovery"
            );
        }
    }

    #[test]
    fn reload_status_serializes_to_documented_shape() {
        // shell::config-status publishes this shape via response_format; pin the
        // operator/automation contract (snake_case outcome + the three fields) so
        // it cannot drift silently.
        let mut s = ReloadStatus::default();
        let v = serde_json::to_value(&s).expect("serialize");
        assert_eq!(v["last_outcome"], "applied");
        assert_eq!(v["last_error"], serde_json::Value::Null);
        assert_eq!(v["rejected_reloads"], 0);

        s.record_rejected("host backend init: boom".into());
        let v = serde_json::to_value(&s).expect("serialize");
        assert_eq!(v["last_outcome"], "rejected");
        assert_eq!(v["last_error"], "host backend init: boom");
        assert_eq!(v["rejected_reloads"], 1);
    }

    #[tokio::test]
    async fn boot_reconcile_fails_closed_on_invalid_or_unreachable_config() {
        // F1: at boot, an invalid OR unfetchable authoritative config must abort
        // startup (fail-closed) — NOT keep last-good like a steady-state reload.
        // A valid config reconciles cleanly.
        let dir = std::env::temp_dir().join("shell-reconcile-failclosed-9b3c");
        std::fs::create_dir_all(&dir).unwrap();
        let iii = iii_sdk::register_worker("ws://127.0.0.1:59591", iii_sdk::InitOptions::default());
        let mut good = ShellConfig::default();
        good.fs.host_roots = vec![dir.clone()];
        let state = AppState {
            runtime: Arc::new(RwLock::new(build_runtime(&good, &iii).expect("initial"))),
            code_cells: None,
            iii: iii.clone(),
            reload_lock: Arc::new(Mutex::new(())),
            reload_status: Arc::new(RwLock::new(ReloadStatus::default())),
        };

        // Invalid (unjailed default) authoritative config → fail closed.
        let res = reconcile_with(&state, || async {
            Ok::<_, String>(ShellConfig::default().to_json())
        })
        .await;
        assert!(
            res.is_err(),
            "boot reconcile must fail closed on an invalid stored config"
        );

        // Transient fetch failure → fail closed too.
        let res = reconcile_with(&state, || async {
            Err::<Value, String>("get timed out".into())
        })
        .await;
        assert!(
            res.is_err(),
            "boot reconcile must fail closed on a transient fetch failure"
        );

        // A valid config reconciles cleanly.
        let mut good2 = ShellConfig::default();
        good2.fs.host_roots = vec![dir.clone()];
        let res = reconcile_with(&state, {
            let g = good2.clone();
            move || async move { Ok::<_, String>(g.to_json()) }
        })
        .await;
        assert!(res.is_ok(), "boot reconcile applies a valid config");
    }
}
