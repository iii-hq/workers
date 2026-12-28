//! Worker boot and shutdown wiring.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient};
use serde::Deserialize;
use tokio::sync::RwLock;
use tokio::task::JoinHandle;

use crate::adapter::{QueueAdapter, SwappableAdapter};
use crate::adapters::builtin::BuiltinAdapter;
#[cfg(feature = "rabbitmq")]
use crate::adapters::rabbitmq::RabbitMQAdapter;
use crate::adapters::redis::RedisAdapter;
use crate::config::{
    DEFAULT_SUBSCRIBER_RETENTION_MS, QueueConfig, RunJobsIn, adapter_config_value,
};
use crate::insiders::Insiders;
use crate::runtime::FunctionQueueRuntime;
use crate::steps::Steps;
use crate::store::{FileStore, InMemoryStore, QueueStore};
use crate::subscribers::{IiiInvoker, Invoker, Subscribers, observe_engine_events};

const LIST_WORKERS_FUNCTION_ID: &str = "engine::workers::list";
pub const BUILTIN_III_QUEUE_WORKER_ID: &str = "iii-queue";

pub type ConfigCell = Arc<RwLock<Arc<QueueConfig>>>;
pub type ApplyLock = Arc<RwLock<()>>;

pub struct BootHandle {
    pub adapter: Arc<SwappableAdapter>,
    pub subscribers: Subscribers,
    pub config: ConfigCell,
    pub apply_lock: ApplyLock,
    pub runtime: FunctionQueueRuntime,
    connection_supervisor: JoinHandle<()>,
    recorder: JoinHandle<()>,
    /// Keeps `queue::native-ui`, the app the iii app draws, registered.
    _native_ui: iii_native_ui::NativeUiHandle,
}

impl BootHandle {
    pub async fn shutdown(self) {
        self.recorder.abort();
        {
            // Under the apply lock, so an adapter rebuild is never cut halfway.
            let _guard = self.apply_lock.write().await;
            self.connection_supervisor.abort();
            let _ = self.connection_supervisor.await;
        }
        self.runtime.shutdown().await;
        self.subscribers.shutdown().await;
    }
}

pub async fn start(project_iii: Arc<IIIClient>, config: QueueConfig) -> anyhow::Result<BootHandle> {
    guard_against_builtin_iii_queue(&project_iii).await?;

    // Deliveries held for an unregistered target or across an engine restart
    // re-check on engine registry changes, never on a timer.
    // One for the worker: what leaves and what calls are told to the same.
    let steps = Steps::new(project_iii.clone());
    let engine_events = observe_engine_events(&project_iii, steps.clone());
    let mut iii_invoker =
        IiiInvoker::new(project_iii.clone()).with_engine_events(engine_events.clone());
    if config.run_jobs_in == RunJobsIn::Worker {
        // A worker without a namespace runs in the engine's `default`.
        let namespace = project_iii
            .namespace()
            .unwrap_or_else(|| "default".to_string());
        iii_invoker = iii_invoker.with_worker_namespace(namespace);
    }
    let invoker: Arc<dyn Invoker> = Arc::new(iii_invoker);
    // No fallback to builtin on a bad config: an adapter that fails to build
    // at boot (e.g. redis/rabbitmq unreachable) must fail the boot itself,
    // matching the engine's `make_adapter` behavior for `iii-queue`.
    let built = build_adapter(&config, invoker.clone()).await?;
    let adapter = Arc::new(SwappableAdapter::new(built, adapter_identity_name(&config)));
    let config = Arc::new(RwLock::new(Arc::new(config.normalized())));
    let apply_lock = Arc::new(RwLock::new(()));

    let runtime = FunctionQueueRuntime::new(
        project_iii.clone(),
        adapter.clone(),
        invoker,
        config.clone(),
        apply_lock.clone(),
    );
    let subscribers = Subscribers::new(adapter.clone()).with_config(config.clone());

    // Restore every authoritative queue before exposing queue::define. This
    // closes the startup race where a concurrent definition could otherwise
    // be replaced by a stale boot snapshot. Restored jobs wait for their
    // target function to appear, so starting before dependent workers is safe.
    runtime.start().await?;

    crate::functions::register_all(&project_iii, adapter.clone(), runtime.clone(), steps);
    let recent = crate::overview::Recorder::default();
    let recorder = recent.start(adapter.clone());
    crate::overview::register(
        &project_iii,
        adapter.clone(),
        runtime.clone(),
        recent,
        subscribers.clone(),
        Insiders::new(project_iii.clone(), engine_events, runtime.asked()),
    );
    // Every subscriber is a `queue::on-message` observer.
    crate::on_message::register(&project_iii, subscribers.clone());
    // After the functions it calls.
    let native_ui = crate::native_ui::register(&project_iii);

    let connection_supervisor = tokio::spawn(supervise_connection(
        adapter.clone(),
        runtime.clone(),
        subscribers.clone(),
    ));

    Ok(BootHandle {
        adapter,
        subscribers,
        config,
        apply_lock,
        runtime,
        connection_supervisor,
        recorder,
        _native_ui: native_ui,
    })
}

const RECONNECT_INITIAL: Duration = Duration::from_secs(1);
/// How long the supervisor watches one adapter before re-reading the
/// current one, so an adapter swapped in by a configuration change is
/// watched too.
const SUPERVISE_INTERVAL: Duration = Duration::from_secs(5);
const RECONNECT_MAX: Duration = Duration::from_secs(30);

/// Rebuilds the adapter whenever its broker connection is lost (a RabbitMQ
/// restart, say), so queues, consumers and subscribers come back without
/// restarting the worker. Retries with backoff until the broker answers.
async fn supervise_connection(
    adapter: Arc<SwappableAdapter>,
    runtime: FunctionQueueRuntime,
    subscribers: Subscribers,
) {
    loop {
        let lost = adapter.current().await;
        if tokio::time::timeout(SUPERVISE_INTERVAL, lost.connection_lost())
            .await
            .is_err()
        {
            continue;
        }
        // A configuration swap may already have replaced it.
        let current = adapter.current().await;
        if !Arc::ptr_eq(&lost, &current) {
            continue;
        }
        tracing::warn!("queue adapter connection lost; reconnecting");
        let mut backoff = RECONNECT_INITIAL;
        loop {
            match runtime.reconnect_adapter(&lost, &subscribers).await {
                Ok(()) => {
                    tracing::info!("queue adapter reconnected");
                    break;
                }
                Err(error) => {
                    tracing::error!(
                        error = %error,
                        retry_in_ms = backoff.as_millis() as u64,
                        "queue adapter reconnect failed"
                    );
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(RECONNECT_MAX);
                }
            }
        }
    }
}

/// Adapter factory: resolves `config`'s effective adapter name to a live
/// [`QueueAdapter`]. This is the single dispatch point every adapter (both
/// the ones this worker implements and any future one) is wired in from --
/// `boot::start` uses it at boot and `configuration::swap_adapter` reuses it
/// for hot-swaps, so both paths apply the exact same "which adapter for this
/// config" logic.
///
/// Errors are never papered over with a fallback to `builtin`: a caller that
/// wants a different failure policy (e.g. the hot-swap path keeping the
/// previous adapter alive) decides that at the call site.
pub async fn build_adapter(
    config: &QueueConfig,
    invoker: Arc<dyn Invoker>,
) -> anyhow::Result<Arc<dyn QueueAdapter>> {
    let name = config.effective_adapter_name();
    match name {
        // Legacy worker aliases keep working: they select the builtin store
        // backend (`build_store` already dispatches `store_method` between
        // in-memory and file-backed).
        "builtin" | "in_memory" | "file_based" => {
            let store = build_store(config).await?;
            let adapter = BuiltinAdapter::new(store, invoker);
            // The subscribers of the last process did not leave, this worker
            // did. So they get at least the default time to come back, also
            // where the configuration gives an observer that leaves less.
            let retain = config
                .subscriber_retention()
                .max(Duration::from_millis(DEFAULT_SUBSCRIBER_RETENTION_MS));
            adapter.restore_routes(retain).await?;
            Ok(Arc::new(adapter))
        }
        "redis" => {
            let adapter_cfg = adapter_config_value(config);
            let adapter = RedisAdapter::from_config(adapter_cfg.as_ref(), invoker).await?;
            Ok(Arc::new(adapter))
        }
        #[cfg(feature = "rabbitmq")]
        "rabbitmq" => {
            let adapter_cfg = adapter_config_value(config);
            let adapter = RabbitMQAdapter::from_config(adapter_cfg.as_ref(), invoker).await?;
            Ok(Arc::new(adapter))
        }
        #[cfg(not(feature = "rabbitmq"))]
        "rabbitmq" => {
            anyhow::bail!(
                "queue adapter 'rabbitmq' requires the standalone queue worker to be built \
                 with the `rabbitmq` feature enabled"
            )
        }
        #[cfg(test)]
        "memory" => Ok(Arc::new(crate::adapters::memory::MemoryAdapter::new(
            invoker,
        ))),
        other => anyhow::bail!(
            "queue adapter '{other}' is not implemented by the standalone queue worker yet"
        ),
    }
}

/// The transport identity behind `config`'s effective adapter, for
/// [`SwappableAdapter::new`]/[`SwappableAdapter::replace`]. Distinct from
/// `config.effective_adapter_name()`: the legacy `in_memory`/`file_based`
/// aliases both select the `builtin` transport, so they report as `"builtin"`
/// here too (matching the identity `build_adapter` actually constructs).
pub fn adapter_identity_name(config: &QueueConfig) -> &str {
    match config.effective_adapter_name() {
        "in_memory" | "file_based" => "builtin",
        other => other,
    }
}

pub async fn build_store(config: &QueueConfig) -> anyhow::Result<Arc<dyn QueueStore>> {
    let adapter_name = config.effective_adapter_name();
    if adapter_name != "builtin" && adapter_name != "file_based" && adapter_name != "in_memory" {
        anyhow::bail!(
            "queue adapter '{adapter_name}' is not implemented by the standalone queue worker yet"
        );
    }

    let builtin = builtin_adapter_config(config)?;
    let store_method = builtin.store_method.as_deref().unwrap_or(adapter_name);
    match store_method {
        "file_based" => {
            let path = file_store_path(&builtin);
            let save_interval_ms = builtin.save_interval_ms.unwrap_or(5000);
            let store = FileStore::open_dir(&path, save_interval_ms).await?;
            tracing::info!(store = "file_based", path = %path.display(), "queue store ready");
            Ok(Arc::new(store))
        }
        "builtin" | "in_memory" => {
            tracing::info!(
                store = "in_memory",
                "queue store ready; jobs do not survive restarts"
            );
            Ok(Arc::new(InMemoryStore::new()))
        }
        other => anyhow::bail!("unknown builtin queue store_method '{other}'"),
    }
}

/// The directory of the file store `config` selects, the same for every way of
/// writing it, or `None` when `config` selects anything else.
pub(crate) fn file_store_dir(config: &QueueConfig) -> Option<PathBuf> {
    let adapter_name = config.effective_adapter_name();
    if !matches!(adapter_name, "builtin" | "file_based" | "in_memory") {
        return None;
    }
    let builtin = builtin_adapter_config(config).ok()?;
    if builtin.store_method.as_deref().unwrap_or(adapter_name) != "file_based" {
        return None;
    }
    let path = file_store_path(&builtin);
    Some(std::fs::canonicalize(&path).unwrap_or(path))
}

/// An absent `adapter` / `adapter.config` means builtin defaults; Null does not
/// deserialize into the struct, so only parse an actual object.
fn builtin_adapter_config(config: &QueueConfig) -> serde_json::Result<BuiltinAdapterConfig> {
    match config
        .adapter
        .as_ref()
        .and_then(|adapter| adapter.config.clone())
    {
        Some(value) if !value.is_null() => serde_json::from_value(value),
        _ => Ok(BuiltinAdapterConfig::default()),
    }
}

fn file_store_path(builtin: &BuiltinAdapterConfig) -> PathBuf {
    let configured_path = builtin
        .file_path
        .clone()
        .unwrap_or_else(|| iii_worker_paths::default_path("data/queue"));
    iii_worker_paths::resolve_path(configured_path)
}

async fn guard_against_builtin_iii_queue(iii: &Arc<IIIClient>) -> anyhow::Result<()> {
    let workers_list = iii
        .call(CallRequest {
            function_id: LIST_WORKERS_FUNCTION_ID.to_string(),
            payload: serde_json::json!({}),
            action: None,
            timeout_ms: Some(5000),
        })
        .await
        .map_err(|e| anyhow::anyhow!("failed to query {LIST_WORKERS_FUNCTION_ID}: {e}"))?;

    if builtin_iii_queue_active(&workers_list) {
        anyhow::bail!(
            "cannot start the queue worker: the built-in iii-queue worker is active and serves the \
             same queues. Remove iii-queue from the engine config, then start this worker."
        );
    }

    Ok(())
}

fn builtin_iii_queue_active(workers_list: &serde_json::Value) -> bool {
    workers_list
        .get("workers")
        .and_then(|workers| workers.as_array())
        .is_some_and(|workers| {
            workers.iter().any(|worker| {
                worker.get("id").and_then(|v| v.as_str()) == Some(BUILTIN_III_QUEUE_WORKER_ID)
                    || worker.get("name").and_then(|v| v.as_str())
                        == Some(BUILTIN_III_QUEUE_WORKER_ID)
            })
        })
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct BuiltinAdapterConfig {
    #[serde(default)]
    store_method: Option<String>,
    #[serde(default)]
    file_path: Option<String>,
    #[serde(default)]
    save_interval_ms: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AdapterEntry;
    use crate::test_invoker::{TestInvoker, test_invoker};
    use serde_json::json;
    use uuid::Uuid;

    #[test]
    fn detects_builtin_iii_queue_by_id() {
        let workers_list = json!({
            "workers": [
                { "id": "iii-queue", "name": "queue builtin", "status": "connected" },
                { "id": "shell", "name": "shell", "status": "connected" },
            ]
        });
        assert!(builtin_iii_queue_active(&workers_list));
    }

    #[test]
    fn detects_builtin_iii_queue_by_name() {
        let workers_list = json!({
            "workers": [
                { "id": "worker-123", "name": "iii-queue", "status": "connected" },
            ]
        });
        assert!(builtin_iii_queue_active(&workers_list));
    }

    #[test]
    fn no_match_when_absent() {
        let workers_list = json!({
            "workers": [
                { "id": "shell", "name": "shell", "status": "connected" },
            ]
        });
        assert!(!builtin_iii_queue_active(&workers_list));
    }

    #[test]
    fn no_match_when_workers_empty() {
        assert!(!builtin_iii_queue_active(&json!({ "workers": [] })));
    }

    #[test]
    fn no_match_when_workers_missing() {
        assert!(!builtin_iii_queue_active(&json!({})));
    }

    /// A restart of the worker routes each topic as the last process did.
    #[tokio::test]
    async fn build_adapter_restores_the_subscribers_of_the_last_start() {
        let dir = std::env::temp_dir().join(format!("queue_restart_{}", uuid::Uuid::new_v4()));
        let config = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "builtin".to_string(),
                config: Some(json!({
                    "store_method": "file_based",
                    "file_path": dir.to_string_lossy(),
                })),
            }),
            ..QueueConfig::default()
        };
        let paused = crate::subscriber_config::SubscriberQueueConfig {
            concurrency: Some(0),
            ..Default::default()
        };
        let first = build_adapter(&config, noop_invoker()).await.unwrap();
        let subscriber = crate::subscribers::Subscriber::new("a");
        first
            .subscribe("orders", "a", subscriber, Some(paused))
            .await;
        first.shutdown().await;
        drop(first);
        let second = build_adapter(&config, noop_invoker()).await.unwrap();
        second
            .enqueue("orders", json!(1), None, None)
            .await
            .unwrap();
        second.shutdown().await;
        drop(second);
        let store = build_store(&config).await.unwrap();
        assert_eq!(store.topic_stats("orders::a").await.depth, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn build_store_defaults_to_in_memory_without_adapter() {
        let config = QueueConfig::default();
        let store = build_store(&config).await.unwrap();
        store.enqueue("demo", json!({"ok": true})).await.unwrap();
    }

    #[tokio::test]
    async fn build_store_accepts_adapter_without_config() {
        let config = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "builtin".to_string(),
                config: None,
            }),
            ..QueueConfig::default()
        };
        let store = build_store(&config).await.unwrap();
        store.enqueue("demo", json!({"ok": true})).await.unwrap();
    }

    #[tokio::test]
    async fn build_store_accepts_file_based_config() {
        let dir = std::env::temp_dir().join(format!("queue_boot_{}", Uuid::new_v4()));
        let config = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "builtin".to_string(),
                config: Some(json!({
                    "store_method": "file_based",
                    "file_path": dir.to_string_lossy(),
                    "save_interval_ms": 5
                })),
            }),
            ..QueueConfig::default()
        };
        let store = build_store(&config).await.unwrap();
        store.enqueue("demo", json!({"ok": true})).await.unwrap();
        assert!(dir.join("queue_store.json").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    struct NoopInvoker;

    #[async_trait::async_trait]
    impl TestInvoker for NoopInvoker {
        async fn call(
            &self,
            _function_id: &str,
            _payload: serde_json::Value,
        ) -> Result<Option<serde_json::Value>, String> {
            Ok(None)
        }
    }
    test_invoker!(NoopInvoker);

    fn noop_invoker() -> Arc<dyn Invoker> {
        Arc::new(NoopInvoker)
    }

    #[tokio::test]
    async fn build_adapter_defaults_to_builtin_without_config() {
        let adapter = build_adapter(&QueueConfig::default(), noop_invoker())
            .await
            .unwrap();
        adapter
            .enqueue("demo", json!({"ok": true}), None, None)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn build_adapter_accepts_legacy_in_memory_alias() {
        let config = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "in_memory".to_string(),
                config: None,
            }),
            ..QueueConfig::default()
        };
        build_adapter(&config, noop_invoker()).await.unwrap();
    }

    #[tokio::test]
    async fn build_adapter_accepts_legacy_file_based_alias() {
        let dir = std::env::temp_dir().join(format!("queue_boot_adapter_{}", Uuid::new_v4()));
        let config = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "file_based".to_string(),
                config: Some(json!({
                    "file_path": dir.to_string_lossy(),
                    "save_interval_ms": 5
                })),
            }),
            ..QueueConfig::default()
        };
        build_adapter(&config, noop_invoker()).await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn build_adapter_rejects_unknown_adapter() {
        let config = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "sqs".to_string(),
                config: None,
            }),
            ..QueueConfig::default()
        };
        let err = match build_adapter(&config, noop_invoker()).await {
            Ok(_) => panic!("expected 'sqs' to be rejected"),
            Err(err) => err,
        };
        assert_eq!(
            err.to_string(),
            "queue adapter 'sqs' is not implemented by the standalone queue worker yet"
        );
    }

    #[cfg(not(feature = "rabbitmq"))]
    #[tokio::test]
    async fn build_adapter_rabbitmq_without_feature_mentions_the_feature() {
        let config = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "rabbitmq".to_string(),
                config: None,
            }),
            ..QueueConfig::default()
        };
        let err = match build_adapter(&config, noop_invoker()).await {
            Ok(_) => panic!("expected 'rabbitmq' to be rejected without the feature"),
            Err(err) => err,
        };
        assert!(
            err.to_string().contains("rabbitmq"),
            "error should mention the missing feature: {err}"
        );
        assert!(
            err.to_string().contains("feature"),
            "error should mention the missing feature: {err}"
        );
    }

    #[tokio::test]
    async fn build_adapter_selects_memory_test_adapter() {
        let config = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "memory".to_string(),
                config: None,
            }),
            ..QueueConfig::default()
        };
        let adapter = build_adapter(&config, noop_invoker()).await.unwrap();
        adapter
            .enqueue("demo", json!({"ok": true}), None, None)
            .await
            .unwrap();
    }

    #[test]
    fn adapter_identity_name_maps_legacy_aliases_to_builtin() {
        let in_memory = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "in_memory".to_string(),
                config: None,
            }),
            ..QueueConfig::default()
        };
        let file_based = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "file_based".to_string(),
                config: None,
            }),
            ..QueueConfig::default()
        };
        assert_eq!(adapter_identity_name(&in_memory), "builtin");
        assert_eq!(adapter_identity_name(&file_based), "builtin");
        assert_eq!(adapter_identity_name(&QueueConfig::default()), "builtin");
    }

    #[test]
    fn adapter_identity_name_passes_through_other_names() {
        let redis = QueueConfig {
            adapter: Some(AdapterEntry {
                name: "redis".to_string(),
                config: None,
            }),
            ..QueueConfig::default()
        };
        assert_eq!(adapter_identity_name(&redis), "redis");
    }
}
