//! Configuration worker integration.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::fx::{Call, Fx};
use iii_sdk::{CallRequest, Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
use serde_json::{Value, json};

use crate::boot::ConfigCell;
use crate::config::QueueConfig;
use crate::fx::{ConfigurationEnsure, ConfigurationGet, ConfigurationRegister};
use crate::runtime::FunctionQueueRuntime;
use crate::subscribers::Subscribers;
#[cfg(test)]
use crate::{adapter::SwappableAdapter, boot, subscribers::Invoker};

pub const DEFAULT_CONFIG_ID: &str = "queue";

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
pub const CONFIG_FN_ID: &str = "queue::on-config-change";
/// The configuration worker's change event source.
const CONFIG_UPDATED_FN: &str = "configuration::on-updated";
const CONFIG_RETRIES: u32 = 3;
const CONFIG_RETRY_BACKOFF_MS: u64 = 250;
const CONFIG_BUS_TIMEOUT_MS: u64 = 10_000;

pub fn new_cell(config: QueueConfig) -> ConfigCell {
    Arc::new(tokio::sync::RwLock::new(Arc::new(config.normalized())))
}

pub async fn register_config(iii: &IIIClient, seed: Option<&QueueConfig>) -> Result<(), String> {
    let mut payload = json!({
        "id": config_id(),
        "name": "Queue",
        "description": "How queued work is stored and run.",
        "schema": QueueConfig::json_schema(),
        "metadata": { "ui_form": DEFAULT_CONFIG_ID },
    });
    // The candidate (seed, else the durable packaged default) is forwarded
    // unconditionally: `configuration::ensure` installs it atomically ONLY
    // against an absent/null entry, so a stored operator/Compose override
    // (even `false`/`0`/`""`) is preserved without a client-side
    // read-then-register race.
    let seed = seed
        .cloned()
        .unwrap_or_else(QueueConfig::packaged_default)
        .normalized();
    payload["initial_value"] = seed.to_json();
    initialization::ensure_with(payload, |function, payload| {
        // `ensure`, or `get` then `register` on an engine without it.
        call_configuration_with_retry(iii, function, payload, CONFIG_BUS_TIMEOUT_MS)
            .fx::<Call<ConfigurationEnsure>>()
            .fx::<Call<ConfigurationGet>>()
            .fx::<Call<ConfigurationRegister>>()
    })
    .await?; // a statement: the types above cover only this call
    Ok(())
}

pub async fn fetch_config(iii: &IIIClient) -> Result<QueueConfig, String> {
    match try_get_config_value(iii).await? {
        Some(value) if !value.is_null() => QueueConfig::from_json(&value).map(|c| c.normalized()),
        _ => {
            tracing::info!(
                "no `{config_entry}` configuration value stored; using durable packaged default",
                config_entry = config_id()
            );
            Ok(QueueConfig::packaged_default())
        }
    }
}

/// Replace the authoritative queue configuration. `configuration::set`
/// replaces the whole value, so callers must merge against their current
/// snapshot before invoking this helper.
pub async fn persist_config(iii: &IIIClient, config: &QueueConfig) -> Result<(), String> {
    config.validate()?;
    let payload = json!({ "id": config_id(), "value": config.to_json() });
    let result = call_configuration_with_retry(
        iii,
        "configuration::set",
        payload.clone(),
        CONFIG_BUS_TIMEOUT_MS,
    )
    .await;

    match result {
        Ok(_) => Ok(()),
        Err(error) if schema_unavailable(&error) => {
            // The configuration fs adapter can briefly remove and recreate a
            // persisted entry while the engine rewrites seeded configuration.
            // Re-attach the worker-owned schema before retrying the write so a
            // queue definition cannot remain permanently unwritable after that
            // startup race.
            tracing::warn!(
                config_id = config_id(),
                "queue configuration schema disappeared; registering it again"
            );
            register_config(iii, Some(config))
                .await
                .map_err(|register_error| {
                    format!("{error}; configuration schema recovery failed: {register_error}")
                })?;
            call_configuration_with_retry(
                iii,
                "configuration::set",
                payload,
                CONFIG_BUS_TIMEOUT_MS,
            )
            .await?;
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn schema_unavailable(error: &str) -> bool {
    error.contains("SCHEMA_UNAVAILABLE")
}

/// Register `queue::on-config-change` and observe `configuration::on-updated`
/// with it, filtered to the `configuration:updated` events of this worker's
/// entry. The handler ignores the event and re-fetches the authoritative
/// value. The observer stays `pending` until the configuration worker hosts
/// the function; it lives as long as the worker's connection.
pub fn observe_config_changes(
    iii: &Arc<IIIClient>,
    runtime: FunctionQueueRuntime,
    subscribers: Subscribers,
) -> ObserverHandle {
    iii.register_function(
        CONFIG_FN_ID,
        RegisterFunction::new_async(move |_payload: ConfigChangeRequest| {
            let runtime = runtime.clone();
            let subscribers = subscribers.clone();
            async move {
                on_config_change(runtime, subscribers).await;
                Ok::<_, Error>(ConfigChangeAck { ok: true })
            }
        })
        .description("Internal: reload queue configuration from the authoritative store.")
        .metadata(json!({ "internal": true })),
    );

    iii.observe(
        Source::function(CONFIG_UPDATED_FN)
            .filters(config_update_filters(config_id()))
            .capture([Capture::Output]),
        CONFIG_FN_ID,
    )
}

/// Selects the `configuration:updated` events of one entry.
fn config_update_filters(config_id: &str) -> Value {
    json!({
        "input.id": { "$eq": config_id },
        "input.event_type": { "$eq": "configuration:updated" },
    })
}

async fn on_config_change(runtime: FunctionQueueRuntime, subscribers: Subscribers) {
    if let Err(err) = runtime.refresh_config(&subscribers).await {
        tracing::error!(error = %err, "queue config-change: apply failed; keeping previous live configuration");
    }
}

pub fn swap_needed(old: &QueueConfig, new: &QueueConfig) -> bool {
    effective_adapter(old) != effective_adapter(new)
}

fn effective_adapter(config: &QueueConfig) -> (String, Value) {
    // A file store is its directory: a swap to the same one under another
    // spelling would put a second live store on its journal.
    if let Some(dir) = crate::boot::file_store_dir(config) {
        return ("file_based".to_string(), json!(dir.to_string_lossy()));
    }
    (
        config.effective_adapter_name().to_string(),
        config
            .adapter
            .as_ref()
            .and_then(|adapter| adapter.config.clone())
            .unwrap_or(Value::Null),
    )
}

#[cfg(test)]
async fn swap_adapter(
    adapter: &Arc<SwappableAdapter>,
    subscribers: &Subscribers,
    invoker: Arc<dyn Invoker>,
    next: &QueueConfig,
) -> anyhow::Result<()> {
    let new_adapter = boot::build_adapter(next, invoker).await?;
    let old_adapter = adapter.current().await;
    let name = boot::adapter_identity_name(next).to_string();
    subscribers.take_over(adapter, new_adapter, name).await;
    old_adapter.shutdown().await;
    Ok(())
}

#[path = "../../crates/config-client/src/initialization.rs"]
mod initialization;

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

/// Read the assigned entry without treating unrelated failures as permission to seed.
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
            Ok(value) => return Ok(value),
            Err(err) => {
                last_err = err.to_string();
                if matches!(&err, iii_sdk::errors::Error::Remote { code, .. } if code == "function_not_found" || code == "NOT_FOUND")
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

    /// Failed configuration lookups must not silently replace the selected queue adapter.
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
    use crate::adapter::{QueueAdapter, TopicInfo};
    use crate::config::AdapterEntry;
    use crate::store::TopicStats;
    use crate::subscribers::{RegisteredSubscriber, SubscriberSpec};
    use crate::test_invoker::{TestInvoker, test_invoker};
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    #[derive(Default)]
    struct MockAdapter {
        subscribe_calls: AtomicUsize,
        enqueue_calls: AtomicUsize,
        shutdown_calls: AtomicU64,
    }

    #[async_trait]
    impl QueueAdapter for MockAdapter {
        fn function_queues(
            self: std::sync::Arc<Self>,
        ) -> Option<std::sync::Arc<dyn crate::adapter::FunctionQueues>> {
            Some(self)
        }

        async fn enqueue(
            &self,
            _topic: &str,
            _data: Value,
            _traceparent: Option<String>,
            _baggage: Option<String>,
        ) -> anyhow::Result<()> {
            self.enqueue_calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        async fn subscribe(
            &self,
            _topic: &str,
            _id: &str,
            _subscriber: crate::subscribers::Subscriber,
            _queue_config: Option<crate::subscriber_config::SubscriberQueueConfig>,
        ) {
            self.subscribe_calls.fetch_add(1, Ordering::SeqCst);
        }

        async fn unsubscribe(&self, _topic: &str, _id: &str, _retain: Duration) {}

        async fn redrive_dlq(&self, _topic: &str) -> anyhow::Result<u64> {
            Ok(0)
        }

        async fn redrive_dlq_message(
            &self,
            _topic: &str,
            _message_id: &str,
        ) -> anyhow::Result<bool> {
            Ok(false)
        }

        async fn discard_dlq_message(
            &self,
            _topic: &str,
            _message_id: &str,
        ) -> anyhow::Result<bool> {
            Ok(false)
        }

        async fn redrive_dlq_messages(
            &self,
            _topic: &str,
            _message_ids: &[String],
            _within: Duration,
        ) -> anyhow::Result<crate::adapter::Found<String>> {
            Ok(Vec::new().into())
        }

        async fn discard_dlq_messages(
            &self,
            _topic: &str,
            _message_ids: &[String],
            _within: Duration,
        ) -> anyhow::Result<crate::adapter::Found<String>> {
            Ok(Vec::new().into())
        }

        async fn dlq_find(
            &self,
            _topic: &str,
            _message_ids: &[String],
            _within: Duration,
        ) -> anyhow::Result<crate::adapter::Found<Value>> {
            Ok(Vec::new().into())
        }

        async fn dlq_count(&self, _topic: &str) -> anyhow::Result<u64> {
            Ok(0)
        }

        async fn list_topics(&self) -> anyhow::Result<Vec<TopicInfo>> {
            Ok(vec![])
        }

        async fn topic_stats(&self, _topic: &str) -> anyhow::Result<TopicStats> {
            Ok(TopicStats::default())
        }

        async fn shutdown(&self) {
            self.shutdown_calls.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[allow(clippy::too_many_arguments)]
    #[async_trait::async_trait]
    impl crate::adapter::FunctionQueues for MockAdapter {
        async fn note_stage(&self, _: &str, _: u64, _: crate::adapter::Stage) {}

        #[allow(clippy::too_many_arguments)]
        async fn publish_to_function_queue(
            &self,
            _: &str,
            _: &str,
            _: serde_json::Value,
            _: &str,
            _: u32,
            _: u64,
            _: Option<String>,
            _: Option<String>,
            _: Option<String>,
            _: Option<u8>,
        ) -> anyhow::Result<()> {
            anyhow::bail!("function queue publishing is not supported by this adapter")
        }

        async fn setup_function_queue(
            &self,
            _: &str,
            _: &crate::adapter::FunctionQueueConfig,
        ) -> anyhow::Result<()> {
            Ok(())
        }

        async fn consume_function_queue(
            &self,
            _: &str,
            _: u32,
        ) -> anyhow::Result<tokio::sync::mpsc::Receiver<crate::adapter::QueueMessage>> {
            anyhow::bail!("function queue consumption is not supported by this adapter")
        }

        async fn stop_function_queue_consumer(&self, _: &str) -> anyhow::Result<()> {
            Ok(())
        }

        async fn forget_function_queue(&self, _: &str) -> anyhow::Result<()> {
            Ok(())
        }

        async fn ack_function_queue(&self, _: &str, _: u64) -> anyhow::Result<()> {
            Ok(())
        }

        async fn nack_function_queue(&self, _: &str, _: u64, _: u32, _: u32) -> anyhow::Result<()> {
            Ok(())
        }
    }

    struct NoopInvoker;

    #[async_trait]
    impl TestInvoker for NoopInvoker {
        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            Ok(None)
        }
    }
    test_invoker!(NoopInvoker);

    fn noop_invoker() -> Arc<dyn Invoker> {
        Arc::new(NoopInvoker)
    }

    #[tokio::test]
    async fn swap_adapter_keeps_old_adapter_running_when_build_fails() {
        let mock = Arc::new(MockAdapter::default());
        let dyn_adapter: Arc<dyn QueueAdapter> = mock.clone();
        let adapter = Arc::new(SwappableAdapter::new(dyn_adapter, "mock"));
        let subscribers = Subscribers::new(adapter.clone());
        subscribers
            .register(RegisteredSubscriber {
                id: "obs-1".to_string(),
                spec: SubscriberSpec {
                    queue: "demo".to_string(),
                    max_retries: None,
                    backoff_ms: None,
                    queue_config: None,
                    group: None,
                },
                target: None,
            })
            .await
            .unwrap();
        assert_eq!(mock.subscribe_calls.load(Ordering::SeqCst), 1);

        let bad_config = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "not-a-real-adapter".to_string(),
                config: None,
            }),
            ..QueueConfig::default()
        };

        let err = swap_adapter(&adapter, &subscribers, noop_invoker(), &bad_config)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not implemented"));

        // The old adapter must never be shut down, and it must still be the
        // one live behind the `SwappableAdapter`.
        assert_eq!(mock.shutdown_calls.load(Ordering::SeqCst), 0);
        assert_eq!(adapter.current_name().await, "mock");
        adapter
            .enqueue("demo", Value::Null, None, None)
            .await
            .unwrap();
        assert_eq!(mock.enqueue_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn swap_adapter_replaces_transport_and_resubscribes_on_success() {
        let old_mock = Arc::new(MockAdapter::default());
        let old_dyn: Arc<dyn QueueAdapter> = old_mock.clone();
        let adapter = Arc::new(SwappableAdapter::new(old_dyn, "mock"));
        let subscribers = Subscribers::new(adapter.clone());
        subscribers
            .register(RegisteredSubscriber {
                id: "obs-1".to_string(),
                spec: SubscriberSpec {
                    queue: "demo".to_string(),
                    max_retries: None,
                    backoff_ms: None,
                    queue_config: None,
                    group: None,
                },
                target: None,
            })
            .await
            .unwrap();
        assert_eq!(old_mock.subscribe_calls.load(Ordering::SeqCst), 1);

        // A real (dependency-free) config change: builtin -> in-memory,
        // which `build_adapter` resolves successfully.
        let next = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "in_memory".to_string(),
                config: None,
            }),
            ..QueueConfig::default()
        };

        swap_adapter(&adapter, &subscribers, noop_invoker(), &next)
            .await
            .unwrap();

        assert_eq!(
            old_mock.shutdown_calls.load(Ordering::SeqCst),
            1,
            "old adapter must be shut down once the new one is live"
        );
        assert_eq!(adapter.current_name().await, "builtin");
        // The registration is still tracked and was re-subscribed onto the
        // new adapter (a builtin adapter has no externally observable
        // subscribe counter, so this is asserted end-to-end in
        // `subscribers::tests::take_over_attaches_every_registration_to_the_new_adapter`
        // -- here we only assert the registration survived the swap).
        assert_eq!(subscribers.registrations().await.len(), 1);
    }

    #[test]
    fn config_observer_selects_the_entrys_updates() {
        assert_eq!(
            config_update_filters("queue"),
            json!({
                "input.id": { "$eq": "queue" },
                "input.event_type": { "$eq": "configuration:updated" },
            })
        );
    }

    #[test]
    fn swap_needed_ignores_implicit_builtin_default() {
        let old = QueueConfig::default();
        let new = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "builtin".to_string(),
                config: None,
            }),
            ..QueueConfig::default()
        };
        assert!(!swap_needed(&old, &new));
    }

    #[test]
    fn swap_needed_when_adapter_config_changes() {
        let old = QueueConfig::default();
        let new = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "builtin".to_string(),
                config: Some(json!({
                    "store_method": "file_based",
                    "file_path": "./data/queue"
                })),
            }),
            ..QueueConfig::default()
        };
        assert!(swap_needed(&old, &new));
    }

    #[test]
    fn another_spelling_of_the_store_directory_does_not_open_a_second_store_on_its_journal() {
        let dir = std::env::temp_dir().join(format!("queue_swap_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.display().to_string();
        let config = |name: &str, settings: Value| QueueConfig {
            adapter: Some(AdapterEntry {
                name: name.to_string(),
                config: Some(settings),
            }),
            ..QueueConfig::default()
        };
        let current = config(
            "builtin",
            json!({ "store_method": "file_based", "file_path": path, "save_interval_ms": 5000 }),
        );

        for same_store in [
            config(
                "builtin",
                json!({ "store_method": "file_based", "file_path": path, "save_interval_ms": 1000 }),
            ),
            config("file_based", json!({ "file_path": path })),
            config(
                "builtin",
                json!({ "store_method": "file_based", "file_path": format!("{path}/.") }),
            ),
        ] {
            assert!(!swap_needed(&current, &same_store), "{same_store:?}");
        }
        assert!(swap_needed(
            &current,
            &config(
                "file_based",
                json!({ "file_path": format!("{path}/other") })
            )
        ));
        assert!(swap_needed(
            &current,
            &config("in_memory", json!({ "file_path": path }))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn schema_recovery_only_matches_the_missing_schema_error() {
        assert!(schema_unavailable(
            "remote error (SCHEMA_UNAVAILABLE): configuration 'queue' has no schema"
        ));
        assert!(!schema_unavailable(
            "remote error (VALIDATION_FAILED): configuration does not match its schema"
        ));
    }
}
