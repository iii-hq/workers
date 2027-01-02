//! Integration with the `configuration` worker: register a JSON Schema +
//! seed at boot, read the authoritative (env-expanded) value, and observe
//! `configuration::on-updated` so a `configuration:updated` of this entry
//! re-fetches and applies the change. Caps and timeouts hot-reload;
//! `executable`/`headless`/viewport and `frame_density` apply the next time
//! the browser process launches.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
use serde_json::{Value, json};

use crate::config::{RenderChromium, SharedConfig, WorkerConfig};

pub const DEFAULT_CONFIG_ID: &str = "browser";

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
const CONFIG_FN_ID: &str = "browser::on-config-change";
/// The configuration worker's change event.
const ON_UPDATED_FN: &str = "configuration::on-updated";
const CONFIG_TIMEOUT_MS: u64 = 5_000;
const CONFIG_RETRIES: u32 = 3;

/// Refresh the browser schema; seed only after confirming the entry has no stored value.
pub async fn register_config(iii: &IIIClient, seed: Option<&WorkerConfig>) -> Result<(), String> {
    let mut payload = json!({
        "id": config_id(),
        "name": "browser",
        "description": "How the browser starts, looks and behaves.",
        "schema": WorkerConfig::json_schema(),
        "metadata": { "ui_form": DEFAULT_CONFIG_ID },
    });
    // A seed initializes an absent entry; it never replaces a Compose override.
    payload["initial_value"] = seed
        .map(|value| value.to_json())
        .unwrap_or_else(|| WorkerConfig::default().to_json());
    ensure_configuration(iii, payload).await
}

pub async fn fetch_config(iii: &IIIClient) -> Result<WorkerConfig, String> {
    Ok(stored_config(iii).await?.unwrap_or_else(|| {
        tracing::info!("no configuration value found; using built-in defaults");
        WorkerConfig::default()
    }))
}

async fn stored_config(iii: &IIIClient) -> Result<Option<WorkerConfig>, String> {
    match try_get_value(iii).await? {
        Some(v) if !v.is_null() => WorkerConfig::from_json(&v).map(Some),
        _ => Ok(None),
    }
}

/// What holds from now on, by what is stored: see [`for_drawing`].
fn applied(stored: Option<WorkerConfig>, known: &WorkerConfig) -> WorkerConfig {
    stored.unwrap_or_else(|| WorkerConfig {
        render_chromium: known.render_chromium.clone(),
        ..WorkerConfig::default()
    })
}

/// The Chromium for drawing that was named when the worker started. It is the
/// one place that decides then: the settings are not asked, whatever is wrong
/// with it.
static AT_START: std::sync::OnceLock<RenderChromium> = std::sync::OnceLock::new();

/// Takes the start options. An error where one of the two is missing or empty:
/// the worker doesn't start then, for they were meant to decide. A program that
/// isn't there or is another one is said at once, and refused at each drawing.
pub async fn pin_at_start(
    executable: Option<String>,
    sha256: Option<String>,
) -> Result<(), String> {
    let Some(pin) = given(executable, sha256)? else {
        return Ok(());
    };
    let pin = AT_START.get_or_init(|| pin);
    match crate::html_render::pin_problem(pin).await {
        None => tracing::info!(executable = pin.executable, "it alone draws documents"),
        Some(error) => tracing::error!(%error, "no document is drawn until the worker starts anew"),
    }
    Ok(())
}

fn given(
    executable: Option<String>,
    sha256: Option<String>,
) -> Result<Option<RenderChromium>, String> {
    if executable.is_none() && sha256.is_none() {
        return Ok(None);
    }
    let is_there = |it: &Option<String>| it.as_ref().is_some_and(|it| !it.trim().is_empty());
    if !is_there(&executable) || !is_there(&sha256) {
        return Err(
            "--render-chromium and --render-chromium-sha256 (BROWSER_RENDER_CHROMIUM and \
             BROWSER_RENDER_CHROMIUM_SHA256) go together, and neither may be empty"
                .into(),
        );
    }
    Ok(executable
        .zip(sha256)
        .map(|(executable, sha256)| RenderChromium { executable, sha256 }))
}

/// `config` with the start option in the place of what the settings say of the
/// Chromium for drawing. Everything that keeps settings keeps them so.
pub fn held(config: WorkerConfig) -> WorkerConfig {
    match AT_START.get() {
        Some(pin) => pinned(pin, config),
        None => config,
    }
}

/// [`held`] for the settings the worker starts with.
pub fn held_at_start(config: WorkerConfig) -> WorkerConfig {
    if AT_START.get().is_some() && config.render_chromium.is_some() {
        tracing::warn!("`render_chromium` in the settings is ignored: the start option holds");
    }
    held(config)
}

/// Who said which Chromium draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PinnedBy {
    /// The worker's start options.
    Start,
    /// `render_chromium` in the settings.
    Settings,
}

/// See [`PinnedBy`].
pub fn pinned_by() -> PinnedBy {
    match AT_START.get() {
        Some(_) => PinnedBy::Start,
        None => PinnedBy::Settings,
    }
}

/// The settings to draw with, read now: they say which Chromium may
/// (`render_chromium`). Where they can't be read, nobody can tell. A page that
/// asks for no more than any Chromium is drawn with the ones known before, as
/// long as those pin none. Only settings that are there and name none lift a
/// pin that was known: a store that came back empty doesn't.
pub async fn for_drawing(
    iii: &IIIClient,
    known: Arc<WorkerConfig>,
    sandboxed: bool,
) -> Result<Arc<WorkerConfig>, String> {
    if let Some(pin) = AT_START.get() {
        return Ok(Arc::new(pinned(pin, known.as_ref().clone())));
    }
    let read = iii.call(CallRequest {
        function_id: "configuration::get".into(),
        payload: json!({ "id": config_id() }),
        action: None,
        timeout_ms: Some(CONFIG_TIMEOUT_MS),
    });
    let read = match read.await {
        Ok(entry) if entry["value"].is_null() => Ok(None),
        Ok(entry) => WorkerConfig::from_json(&entry["value"]).map(Some),
        Err(error) if is_not_found(&error.to_string()) => Ok(None),
        Err(error) => Err(error.to_string()),
    };
    drawn_with(read, known, sandboxed)
}

fn pinned(pin: &RenderChromium, config: WorkerConfig) -> WorkerConfig {
    WorkerConfig {
        render_chromium: Some(pin.clone()),
        ..config
    }
}

fn drawn_with(
    read: Result<Option<WorkerConfig>, String>,
    known: Arc<WorkerConfig>,
    sandboxed: bool,
) -> Result<Arc<WorkerConfig>, String> {
    let unusable = |why: &str| {
        let code = crate::chromium::MISSING_CODE;
        Err(format!(
            "{code}: the settings for drawing can't be used: {why}"
        ))
    };
    let pinned = known.render_chromium.is_some();
    match read {
        Ok(Some(now)) => Ok(Arc::new(now)),
        Ok(None) if pinned => unusable("they are gone, and they named the Chromium that draws"),
        Ok(None) => Ok(Arc::default()),
        Err(error) if sandboxed || pinned => unusable(&format!("they couldn't be read: {error}")),
        Err(error) => {
            tracing::warn!(%error, "the settings weren't read; drawing with the ones known before");
            Ok(known)
        }
    }
}

/// Initialize atomically when supported, otherwise use the warned legacy path.
async fn ensure_configuration(iii: &IIIClient, payload: serde_json::Value) -> Result<(), String> {
    iii_config_client::initialization::ensure_with(payload, |function, payload| {
        call_configuration_with_retry(iii, function, payload)
    })
    .await
}

/// Treat only the missing-entry code as absence and propagate dependency failures.
async fn try_get_value(iii: &IIIClient) -> Result<Option<Value>, String> {
    match call_configuration_with_retry(iii, "configuration::get", json!({ "id": config_id() }))
        .await
    {
        Ok(resp) => Ok(resp.get("value").cloned()),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The `configuration::on-updated` event, delivered as output. Advisory
/// only: the handler ignores it and re-fetches the authoritative value.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
struct OnConfigChangeRequest {}

#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
struct OnConfigChangeResponse {
    ok: bool,
}

/// Register `browser::on-config-change` and observe
/// `configuration::on-updated` with it: filters on this entry's id and on
/// `configuration:updated`, the event delivered as output. The observer stays
/// `pending` while the configuration worker is absent and lives as long as
/// the connection. `on_change` runs after every successful reload, so timers
/// that read a setting (the tabs' idle deadlines) re-arm on the new value.
pub fn observe_config_changes(
    iii: &IIIClient,
    config: SharedConfig,
    guidance: crate::scrapling::GuidanceState,
    on_change: Arc<dyn Fn() + Send + Sync>,
) -> ObserverHandle {
    let cfg = config.clone();
    let engine = iii.clone();
    iii.register_function(
        CONFIG_FN_ID,
        RegisterFunction::new_async(move |_req: OnConfigChangeRequest| {
            let cfg = cfg.clone();
            let engine = engine.clone();
            let guidance = guidance.clone();
            let on_change = on_change.clone();
            async move {
                if on_config_change(&engine, &cfg, &guidance).await {
                    on_change();
                }
                Ok::<OnConfigChangeResponse, Error>(OnConfigChangeResponse { ok: true })
            }
        })
        .description(
            "Internal: reload browser settings from the authoritative configuration on change.",
        )
        .metadata(json!({ "internal": true })),
    );

    iii.observe(
        Source::function(ON_UPDATED_FN)
            .filters(update_filters(config_id()))
            .capture([Capture::Output]),
        CONFIG_FN_ID,
    )
}

/// Selects the `configuration:updated` events of one entry.
fn update_filters(config_id: &str) -> Value {
    json!({
        "input.id": { "$eq": config_id },
        "input.event_type": { "$eq": "configuration:updated" },
    })
}

/// Reload the configuration; true when the new value is now live.
async fn on_config_change(
    iii: &IIIClient,
    config: &SharedConfig,
    guidance: &crate::scrapling::GuidanceState,
) -> bool {
    match stored_config(iii).await {
        Ok(stored) => {
            let cfg = held(applied(stored, &config.load()));
            crate::scrapling::adaptive::configure_quota(cfg.scrapling.adaptive_quota());
            let inject_guidance = cfg.scrapling.inject_guidance;
            if cfg.render_chromium != config.load().render_chromium {
                let now = cfg.render_chromium.as_ref();
                tracing::warn!(
                    executable = now.map_or("none", |pin| pin.executable.as_str()),
                    sha256 = now.map_or("", |pin| pin.sha256.as_str()),
                    "the Chromium for drawing was changed in the settings"
                );
            }
            config.store(std::sync::Arc::new(cfg));
            // Hot-apply: flipping browser.scrapling.inject_guidance in the
            // console observes or disposes the pre-generate guidance hook live.
            crate::scrapling::apply_guidance(iii, guidance, inject_guidance);
            tracing::info!("browser configuration reloaded");
            true
        }
        Err(e) => {
            tracing::error!(error = %e, "config-change: keeping previous config");
            false
        }
    }
}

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
                    tracing::warn!(
                        function_id,
                        attempt,
                        error = %last_err,
                        "configuration RPC failed; retrying"
                    );
                    tokio::time::sleep(Duration::from_millis(250 * u64::from(attempt))).await;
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

    use super::*;

    // Prevents: half a start option, or an empty one, taken for none, so that
    // the settings would decide after all.
    #[test]
    fn half_a_start_option_is_an_error() {
        let some = |text: &str| Some(text.to_owned());
        assert_eq!(given(None, None), Ok(None));
        for (executable, sha256) in [
            (some("/opt/chrome"), None),
            (None, some("ab")),
            (some("/opt/chrome"), some("")),
            (some(" "), some("ab")),
            (some(""), some("")),
            (some(""), None),
        ] {
            let said = given(executable.clone(), sha256.clone()).unwrap_err();
            assert!(
                said.contains("go together"),
                "{executable:?} {sha256:?}: {said}"
            );
        }
        let whole = given(some("/opt/chrome"), some("ab")).unwrap().unwrap();
        assert_eq!(
            (whole.executable.as_str(), whole.sha256.as_str()),
            ("/opt/chrome", "ab")
        );
    }

    // Prevents: a machine whose settings can't be read right now taken for one
    // that pins no Chromium for drawing.
    #[test]
    fn settings_that_cant_be_read_pin_nothing_and_free_nothing() {
        let pinned = WorkerConfig {
            render_chromium: Some(RenderChromium {
                executable: "/opt/chrome".into(),
                sha256: "a".repeat(64),
            }),
            ..WorkerConfig::default()
        };
        let gone = || Err("no answer".to_owned());
        let plain = Arc::new(WorkerConfig::default());
        let held = Arc::new(pinned.clone());
        for (known, sandboxed) in [(&held, false), (&held, true), (&plain, true)] {
            let error = drawn_with(gone(), known.clone(), sandboxed).unwrap_err();
            assert!(error.starts_with("chromium_missing: "), "{error}");
        }
        // An entry that is missing is no word that the pin was taken away.
        for sandboxed in [false, true] {
            let error = drawn_with(Ok(None), held.clone(), sandboxed).unwrap_err();
            assert!(error.contains("they are gone"), "{error}");
            assert!(drawn_with(Ok(None), plain.clone(), sandboxed).is_ok());
        }
        assert!(drawn_with(gone(), plain.clone(), false).is_ok());
        assert_eq!(applied(None, &held).render_chromium, pinned.render_chromium);
        let lifted = applied(Some(WorkerConfig::default()), &held);
        assert!(lifted.render_chromium.is_none());
        // What stands there now counts, and not what was known.
        let now = drawn_with(Ok(Some(pinned.clone())), plain, false).unwrap();
        assert_eq!(now.render_chromium, pinned.render_chromium);
        let now = drawn_with(Ok(Some(WorkerConfig::default())), held, false).unwrap();
        assert!(now.render_chromium.is_none());
    }

    /// The missing-entry classifier only seeds on the configuration worker's
    /// standalone `NOT_FOUND` envelope; every unrelated failure or compound
    /// code propagates instead of clobbering a stored value with a default.
    #[test]
    fn is_not_found_matches_only_the_envelope_code() {
        assert_missing_entry_contract(super::is_not_found);
    }

    /// The observer selects this entry's updates only; filters always carry
    /// an explicit operator.
    #[test]
    fn update_filters_select_one_entry_s_updates() {
        assert_eq!(
            super::update_filters("browser"),
            serde_json::json!({
                "input.id": { "$eq": "browser" },
                "input.event_type": { "$eq": "configuration:updated" },
            })
        );
    }
}
