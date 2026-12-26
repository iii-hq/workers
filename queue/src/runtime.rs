//! Durable named function-queue lifecycle and provider functions.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::fx::{Fx, Write};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Mutex, Semaphore, mpsc};
use tokio::task::JoinHandle;
use tracing::Instrument;

use crate::adapter::{
    FunctionQueueConfig, FunctionQueues, QueueAdapter, QueueMessage, Stage, SwappableAdapter,
};
use crate::boot::{ApplyLock, ConfigCell};
use crate::config::QueueConfig;
use crate::functions::{PublishAck, PublishInput, not_a_topic};
use crate::fx::Jobs;
use crate::insiders::{Asked, Missed};
use crate::subscribers::{Invoker, Subscribers};
use crate::tries::{self, Delivery};

const MAX_RESTART_REDELIVERIES: u32 = 3;
const DEFAULT_NAMESPACE: &str = "default";
/// Backoff before re-attaching a function-queue consumer whose delivery
/// stream closed (e.g. a broker channel dropped): the first attempt waits
/// this long and each failed attempt doubles it up to
/// [`CONSUMER_RECONNECT_MAX_MS`]. A retry backoff after a failure, not a
/// poll — a healthy consumer never reaches it.
const CONSUMER_RECONNECT_INITIAL_MS: u64 = 100;
const CONSUMER_RECONNECT_MAX_MS: u64 = 5_000;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DefineQueueInput {
    pub queue: String,
    #[serde(default)]
    pub config: FunctionQueueConfig,
    /// Internal metadata injected by the engine when dispatching a worker
    /// function. It is accepted on the wire but intentionally omitted from
    /// the published function schema and never affects queue behavior.
    #[serde(rename = "_caller_worker_id", default, skip_serializing)]
    #[schemars(skip)]
    pub(crate) _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct DefineQueueOutput {
    pub queue: String,
    pub changed: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnqueueInput {
    pub queue: String,
    pub function_id: String,
    pub data: Value,
    #[serde(rename = "messageReceiptId")]
    pub message_receipt_id: String,
    /// Namespace in which the queued target must resolve. The engine sends
    /// this for non-default enqueues and omits it for legacy/default traffic.
    #[serde(default)]
    pub namespace: Option<String>,
    /// Trace context captured by the engine at the enqueue boundary and
    /// restored when the queued function is invoked.
    #[serde(default)]
    pub traceparent: Option<String>,
    #[serde(default)]
    pub baggage: Option<String>,
    /// Internal metadata injected by the engine; see [`DefineQueueInput`].
    #[serde(rename = "_caller_worker_id", default, skip_serializing)]
    #[schemars(skip)]
    pub(crate) _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct EnqueueOutput {
    #[serde(rename = "messageReceiptId")]
    pub message_receipt_id: String,
}

struct ConsumerHandle {
    task: JoinHandle<()>,
}

impl ConsumerHandle {
    fn is_finished(&self) -> bool {
        self.task.is_finished()
    }

    async fn abort_task(self) {
        self.task.abort();
        let _ = self.task.await;
    }
}

type PendingConsumers = BTreeMap<String, ConsumerHandle>;

#[derive(Clone)]
pub struct FunctionQueueRuntime {
    iii: Arc<iii_sdk::IIIClient>,
    adapter: Arc<SwappableAdapter>,
    invoker: Arc<dyn Invoker>,
    config: ConfigCell,
    apply_lock: ApplyLock,
    consumers: Arc<Mutex<BTreeMap<String, ConsumerHandle>>>,
    asked: Asked,
}

impl FunctionQueueRuntime {
    pub fn new(
        iii: Arc<iii_sdk::IIIClient>,
        adapter: Arc<SwappableAdapter>,
        invoker: Arc<dyn Invoker>,
        config: ConfigCell,
        apply_lock: ApplyLock,
    ) -> Self {
        Self {
            iii,
            adapter,
            invoker,
            config,
            apply_lock,
            consumers: Arc::new(Mutex::new(BTreeMap::new())),
            asked: Asked::default(),
        }
    }

    /// The functions each queue was asked to run.
    pub fn asked(&self) -> Asked {
        self.asked.clone()
    }

    pub async fn start(&self) -> anyhow::Result<()> {
        let _guard = self.apply_lock.write().await;
        let config = self.config.read().await.clone();
        let adapter = self.adapter.current().await;
        let pending = self
            .setup_and_start_consumers(adapter, &config.queue_configs)
            .await?;
        self.replace_all_consumers(pending).await?;
        Ok(())
    }

    pub async fn config_snapshot(&self) -> Arc<QueueConfig> {
        self.config.read().await.clone()
    }

    pub async fn shutdown(&self) {
        let adapter = self.adapter.current().await;
        if let Err(error) = self.stop_all_consumers(adapter).await {
            tracing::error!(error = %error, "failed to stop named queue consumers cleanly");
        }
    }

    pub async fn define(&self, input: DefineQueueInput) -> Result<DefineQueueOutput, Error> {
        let queue = input.queue.trim().to_string();
        input.config.validate(&queue).map_err(Error::Handler)?;

        let _guard = self.apply_lock.write().await;
        let current = self.config.read().await.clone();
        let authoritative = crate::configuration::fetch_config(&self.iii)
            .await
            .map_err(|err| Error::Handler(format!("cannot read queue configuration: {err}")))?;
        if current.as_ref() != &authoritative {
            return Err(Error::Handler(
                "queue configuration is still being applied; retry queue::define".to_string(),
            ));
        }
        let changed = authoritative.queue_configs.get(&queue) != Some(&input.config);
        let finished = {
            let consumers = self.consumers.lock().await;
            consumers
                .get(&queue)
                .is_some_and(ConsumerHandle::is_finished)
        };
        let adapter = self.adapter.current().await;
        if finished && let Some(handle) = self.consumers.lock().await.remove(&queue) {
            self.stop_consumer(adapter.clone(), &queue, handle)
                .await
                .map_err(|error| {
                    Error::Handler(format!(
                        "cannot restart finished queue '{queue}' consumer: {error}"
                    ))
                })?;
        }
        let already_running = self.consumers.lock().await.contains_key(&queue);
        if !changed && already_running {
            return Ok(DefineQueueOutput {
                queue,
                changed: false,
            });
        }

        let previous_definition = authoritative.queue_configs.get(&queue).cloned();
        validate_queue_update(
            &self.adapter.current_name().await,
            &queue,
            previous_definition.as_ref(),
            &input.config,
        )
        .map_err(Error::Handler)?;

        self.setup_consumer(adapter.clone(), &queue, &input.config)
            .await
            .map_err(|err| Error::Handler(format!("cannot define queue '{queue}': {err}")))?;

        if !changed {
            let consumer = self
                .start_consumer(adapter, &queue, &input.config)
                .await
                .map_err(|err| Error::Handler(format!("cannot start queue '{queue}': {err}")))?;
            self.replace_consumer(queue.clone(), consumer)
                .await
                .map_err(|err| Error::Handler(format!("cannot install queue '{queue}': {err}")))?;
            return Ok(DefineQueueOutput {
                queue,
                changed: false,
            });
        }

        let latest = match crate::configuration::fetch_config(&self.iii).await {
            Ok(latest) => latest,
            Err(error) => {
                let restore_error = self
                    .restore_definition(adapter.clone(), &queue, previous_definition.as_ref())
                    .await
                    .err();
                let mut message = format!(
                    "cannot recheck queue configuration before defining '{queue}': {error}"
                );
                if let Some(error) = restore_error {
                    message.push_str(&format!("; adapter definition rollback failed: {error}"));
                }
                return Err(Error::Handler(message));
            }
        };
        if latest != authoritative {
            let restore_error = self
                .restore_definition(adapter.clone(), &queue, previous_definition.as_ref())
                .await
                .err();
            let mut message = format!(
                "queue configuration changed while defining '{queue}'; retry queue::define"
            );
            if let Some(error) = restore_error {
                message.push_str(&format!("; adapter definition rollback failed: {error}"));
            }
            return Err(Error::Handler(message));
        }
        let mut next = authoritative.clone();
        next.queue_configs
            .insert(queue.clone(), input.config.clone());
        if let Err(error) = crate::configuration::persist_config(&self.iii, &next).await {
            let restore_error = self
                .restore_definition(adapter.clone(), &queue, previous_definition.as_ref())
                .await
                .err();
            let mut message = format!("cannot persist queue '{queue}' definition: {error}");
            if let Some(error) = restore_error {
                message.push_str(&format!("; adapter definition rollback failed: {error}"));
            }
            return Err(Error::Handler(message));
        }

        let previous_consumer = self.consumers.lock().await.remove(&queue);
        if let Some(handle) = previous_consumer
            && let Err(stop_error) = self.stop_consumer(adapter.clone(), &queue, handle).await
        {
            let rollback_error = crate::configuration::persist_config(&self.iii, &authoritative)
                .await
                .err();
            let restore_result = self
                .restore_definition(adapter.clone(), &queue, previous_definition.as_ref())
                .await;
            let restart_error = if restore_result.is_ok() {
                if let Some(previous) = previous_definition.as_ref() {
                    match self.start_consumer(adapter.clone(), &queue, previous).await {
                        Ok(consumer) => self.replace_consumer(queue.clone(), consumer).await.err(),
                        Err(error) => Some(error),
                    }
                } else {
                    None
                }
            } else {
                None
            };
            let mut message = format!("cannot stop queue '{queue}' consumer: {stop_error}");
            if let Some(error) = rollback_error {
                message.push_str(&format!("; configuration rollback failed: {error}"));
            }
            if let Err(error) = restore_result {
                message.push_str(&format!("; adapter definition rollback failed: {error}"));
            }
            if let Some(error) = restart_error {
                message.push_str(&format!("; previous consumer restart failed: {error}"));
            }
            return Err(Error::Handler(message));
        }

        match self
            .start_consumer(adapter.clone(), &queue, &input.config)
            .await
        {
            Ok(consumer) => {
                *self.config.write().await = Arc::new(next);
                self.replace_consumer(queue.clone(), consumer)
                    .await
                    .map_err(|err| {
                        Error::Handler(format!("cannot install queue '{queue}': {err}"))
                    })?;
                Ok(DefineQueueOutput {
                    queue,
                    changed: true,
                })
            }
            Err(start_error) => {
                let rollback_error =
                    crate::configuration::persist_config(&self.iii, &authoritative)
                        .await
                        .err();
                let restart_error = if let Some(previous) = previous_definition.as_ref() {
                    match self.setup_consumer(adapter.clone(), &queue, previous).await {
                        Ok(()) => match self.start_consumer(adapter, &queue, previous).await {
                            Ok(consumer) => {
                                self.replace_consumer(queue.clone(), consumer).await.err()
                            }
                            Err(error) => Some(error),
                        },
                        Err(error) => Some(error),
                    }
                } else {
                    self.restore_definition(adapter, &queue, None).await.err()
                };

                let mut message = format!("cannot start queue '{queue}': {start_error}");
                if let Some(error) = rollback_error {
                    message.push_str(&format!("; configuration rollback failed: {error}"));
                }
                if let Some(error) = restart_error {
                    message.push_str(&format!("; previous consumer restart failed: {error}"));
                }
                Err(Error::Handler(message))
            }
        }
    }

    pub async fn enqueue(&self, input: EnqueueInput) -> Result<EnqueueOutput, Error> {
        let queue = input.queue.trim();
        if queue.is_empty() {
            return Err(Error::Handler("queue is required".to_string()));
        }
        if input.function_id.trim().is_empty() {
            return Err(Error::Handler("function_id is required".to_string()));
        }
        if input.message_receipt_id.trim().is_empty() {
            return Err(Error::Handler("messageReceiptId is required".to_string()));
        }

        crate::functions::check_depth(&input.data)
            .map_err(|err| Error::Handler(format!("{err:#}")))?;

        // Keep the config snapshot and transport stable through publication,
        // while still allowing unrelated enqueue calls to run concurrently.
        let _guard = self.apply_lock.read().await;
        let snapshot = self.config.read().await.clone();
        let config = snapshot.queue_configs.get(queue).ok_or_else(|| {
            Error::Handler(format!(
                "queue '{queue}' is not defined; call queue::define before enqueueing"
            ))
        })?;
        let priority = priority_from_data(&input.data, config.priority_field.as_deref());
        let queues = self.adapter.current().await.function_queues();
        let queues = queues.expect("a queue is defined only on an adapter with function queues");
        queues
            .publish_to_function_queue(
                queue,
                &input.function_id,
                input.data,
                &input.message_receipt_id,
                config.max_retries,
                config.backoff_ms,
                input.traceparent,
                input.baggage,
                input.namespace,
                priority,
            )
            .await
            .fx::<Write<Jobs>>()
            .map_err(|err| Error::Handler(format!("enqueue to '{queue}' failed: {err}")))?;
        self.asked.note(queue, &input.function_id);

        Ok(EnqueueOutput {
            message_receipt_id: input.message_receipt_id,
        })
    }

    /// `queue::publish`: to a topic, never to the name of a queue that is
    /// defined, whoever else listens to it. Waits for a definition that is
    /// being made, as [`Self::enqueue`] does.
    pub async fn publish(&self, input: PublishInput) -> Result<Option<PublishAck>, Error> {
        let _guard = self.apply_lock.read().await;
        let config = self.config.read().await.clone();
        if config.queue_configs.contains_key(&input.topic) {
            return Err(not_a_topic(&input.topic));
        }
        crate::functions::publish(self.adapter.clone(), input).await
    }

    /// Apply an authoritative configuration snapshot. When `replacement` is
    /// present, all consumers are prepared on it before the live transport is
    /// swapped, preserving the previous working adapter on setup failure.
    pub async fn apply_config(
        &self,
        next: QueueConfig,
        replacement: Option<(Arc<dyn QueueAdapter>, String)>,
        subscribers: &Subscribers,
    ) -> anyhow::Result<()> {
        let _guard = self.apply_lock.write().await;
        self.apply_config_locked(next, replacement, subscribers)
            .await
    }

    /// Re-read and apply the newest stored configuration while holding the
    /// same lock used by `queue::define`. Fetching under the lock prevents an
    /// older configuration event from applying after a newer definition.
    pub async fn refresh_config(&self, subscribers: &Subscribers) -> anyhow::Result<()> {
        let _guard = self.apply_lock.write().await;
        let next = crate::configuration::fetch_config(&self.iii)
            .await
            .map_err(anyhow::Error::msg)?;
        let current = self.config.read().await.clone();
        let replacement = if crate::configuration::swap_needed(&current, &next) {
            let adapter = crate::boot::build_adapter(&next, self.invoker.clone()).await?;
            Some((
                adapter,
                crate::boot::adapter_identity_name(&next).to_string(),
            ))
        } else {
            None
        };
        self.apply_config_locked(next, replacement, subscribers)
            .await
    }

    /// Rebuild the adapter from the live configuration after its broker
    /// connection was lost: the same replacement path as an adapter swap
    /// (function queue consumers rebuilt, subscribers resubscribed, the old
    /// adapter shut down), with the configuration unchanged.
    pub async fn reconnect_adapter(
        &self,
        lost: &Arc<dyn QueueAdapter>,
        subscribers: &Subscribers,
    ) -> anyhow::Result<()> {
        // Connect before taking the lock, with a deadline: the broker client
        // has none of its own, and enqueue and define wait on this lock.
        let current = self.config.read().await.clone();
        let adapter = tokio::time::timeout(
            RECONNECT_CONNECT_TIMEOUT,
            crate::boot::build_adapter(&current, self.invoker.clone()),
        )
        .await
        .map_err(|_| anyhow::anyhow!("connecting the queue adapter timed out"))??;
        let _guard = self.apply_lock.write().await;
        // A configuration swap may have replaced the lost adapter meanwhile.
        if !Arc::ptr_eq(lost, &self.adapter.current().await)
            || self.config.read().await.as_ref() != current.as_ref()
        {
            adapter.shutdown().await;
            return Ok(());
        }
        let name = crate::boot::adapter_identity_name(&current).to_string();
        self.apply_config_locked((*current).clone(), Some((adapter, name)), subscribers)
            .await
    }

    async fn apply_config_locked(
        &self,
        next: QueueConfig,
        replacement: Option<(Arc<dyn QueueAdapter>, String)>,
        subscribers: &Subscribers,
    ) -> anyhow::Result<()> {
        next.validate().map_err(anyhow::Error::msg)?;
        let old = self.config.read().await.clone();

        if replacement.is_none() && old.as_ref() == &next {
            return Ok(());
        }

        if let Some((new_adapter, name)) = replacement {
            let old_adapter = self.adapter.current().await;
            self.setup_consumers(new_adapter.clone(), &next.queue_configs)
                .await?;
            if let Err(error) = self.stop_all_consumers(old_adapter.clone()).await {
                let restart = self
                    .setup_and_start_consumers(old_adapter, &old.queue_configs)
                    .await;
                let restart_summary = result_summary(&restart);
                if let Ok(consumers) = restart {
                    self.replace_all_consumers(consumers).await?;
                }
                anyhow::bail!(
                    "cannot stop previous queue consumers before adapter replacement: {error}; consumer restart: {restart_summary}"
                );
            }
            subscribers
                .take_over(&self.adapter, new_adapter.clone(), name)
                .await;

            match self
                .start_consumers(new_adapter.clone(), &next.queue_configs)
                .await
            {
                Ok(pending) => {
                    *self.config.write().await = Arc::new(next);
                    self.replace_all_consumers(pending).await?;
                    old_adapter.shutdown().await;
                    return Ok(());
                }
                Err(error) => {
                    self.adapter
                        .replace_adapter(
                            old_adapter.clone(),
                            crate::boot::adapter_identity_name(&old),
                        )
                        .await;
                    new_adapter.shutdown().await;
                    let rollback = self
                        .setup_and_start_consumers(old_adapter, &old.queue_configs)
                        .await;
                    match rollback {
                        Ok(consumers) => {
                            self.replace_all_consumers(consumers).await?;
                            return Err(error);
                        }
                        Err(rollback_error) => {
                            anyhow::bail!(
                                "queue adapter replacement failed: {error}; previous consumers could not be restored: {rollback_error}"
                            );
                        }
                    }
                }
            }
        }

        let current_adapter = self.adapter.current().await;
        validate_queue_updates(
            &self.adapter.current_name().await,
            &old.queue_configs,
            &next.queue_configs,
        )
        .map_err(anyhow::Error::msg)?;
        if let Err(error) = self
            .setup_consumers(current_adapter.clone(), &next.queue_configs)
            .await
        {
            let rollback = self
                .restore_definitions(current_adapter, &old.queue_configs, &next.queue_configs)
                .await;
            return match rollback {
                Ok(()) => Err(error),
                Err(rollback_error) => Err(anyhow::anyhow!(
                    "queue configuration setup failed: {error}; adapter definition rollback failed: {rollback_error}"
                )),
            };
        }
        if let Err(error) = self.stop_all_consumers(current_adapter.clone()).await {
            let restore = self
                .restore_definitions(
                    current_adapter.clone(),
                    &old.queue_configs,
                    &next.queue_configs,
                )
                .await;
            let restart = self
                .start_consumers(current_adapter, &old.queue_configs)
                .await;
            let restore_summary = result_summary(&restore);
            let restart_summary = result_summary(&restart);
            if let Ok(consumers) = restart {
                self.replace_all_consumers(consumers).await?;
            }
            anyhow::bail!(
                "cannot stop previous queue consumers: {error}; definition rollback: {}; consumer restart: {}",
                restore_summary,
                restart_summary
            );
        }
        if let Err(error) = self
            .forget_removed_definitions(
                current_adapter.clone(),
                &old.queue_configs,
                &next.queue_configs,
            )
            .await
        {
            let restore = self
                .restore_definitions(
                    current_adapter.clone(),
                    &old.queue_configs,
                    &next.queue_configs,
                )
                .await;
            let restart = self
                .start_consumers(current_adapter, &old.queue_configs)
                .await;
            let restore_summary = result_summary(&restore);
            let restart_summary = result_summary(&restart);
            if let Ok(consumers) = restart {
                self.replace_all_consumers(consumers).await?;
            }
            anyhow::bail!(
                "cannot remove stale queue definitions: {error}; definition rollback: {}; consumer restart: {}",
                restore_summary,
                restart_summary
            );
        }
        match self
            .start_consumers(current_adapter.clone(), &next.queue_configs)
            .await
        {
            Ok(pending) => {
                *self.config.write().await = Arc::new(next);
                self.replace_all_consumers(pending).await?;
                Ok(())
            }
            Err(error) => {
                let restore = self
                    .restore_definitions(
                        current_adapter.clone(),
                        &old.queue_configs,
                        &next.queue_configs,
                    )
                    .await;
                let rollback = if restore.is_ok() {
                    self.start_consumers(current_adapter, &old.queue_configs)
                        .await
                } else {
                    Err(anyhow::anyhow!(result_summary(&restore)))
                };
                match rollback {
                    Ok(consumers) => {
                        self.replace_all_consumers(consumers).await?;
                        Err(error)
                    }
                    Err(rollback_error) => anyhow::bail!(
                        "queue configuration apply failed: {error}; previous consumers could not be restored: {rollback_error}"
                    ),
                }
            }
        }
    }

    async fn setup_consumers(
        &self,
        adapter: Arc<dyn QueueAdapter>,
        definitions: &BTreeMap<String, FunctionQueueConfig>,
    ) -> anyhow::Result<()> {
        for (name, config) in definitions {
            self.setup_consumer(adapter.clone(), name, config).await?;
        }
        Ok(())
    }

    async fn start_consumers(
        &self,
        adapter: Arc<dyn QueueAdapter>,
        definitions: &BTreeMap<String, FunctionQueueConfig>,
    ) -> anyhow::Result<PendingConsumers> {
        let mut pending = BTreeMap::new();
        for (name, config) in definitions {
            match self.start_consumer(adapter.clone(), name, config).await {
                Ok(handle) => {
                    pending.insert(name.clone(), handle);
                }
                Err(error) => {
                    let mut cleanup_errors = Vec::new();
                    for (name, handle) in pending {
                        if let Err(cleanup_error) =
                            self.stop_consumer(adapter.clone(), &name, handle).await
                        {
                            cleanup_errors.push(format!("{name}: {cleanup_error}"));
                        }
                    }
                    if !cleanup_errors.is_empty() {
                        anyhow::bail!(
                            "{error}; partial consumer cleanup failed: {}",
                            cleanup_errors.join("; ")
                        );
                    }
                    return Err(error);
                }
            }
        }
        Ok(pending)
    }

    async fn setup_and_start_consumers(
        &self,
        adapter: Arc<dyn QueueAdapter>,
        definitions: &BTreeMap<String, FunctionQueueConfig>,
    ) -> anyhow::Result<PendingConsumers> {
        self.setup_consumers(adapter.clone(), definitions).await?;
        self.start_consumers(adapter, definitions).await
    }

    async fn setup_consumer(
        &self,
        adapter: Arc<dyn QueueAdapter>,
        queue: &str,
        config: &FunctionQueueConfig,
    ) -> anyhow::Result<()> {
        config.validate(queue).map_err(anyhow::Error::msg)?;
        function_queues(adapter)?
            .setup_function_queue(queue, config)
            .await?;
        Ok(())
    }

    async fn start_consumer(
        &self,
        adapter: Arc<dyn QueueAdapter>,
        queue: &str,
        config: &FunctionQueueConfig,
    ) -> anyhow::Result<ConsumerHandle> {
        let adapter = function_queues(adapter)?;
        let receiver = adapter
            .consume_function_queue(queue, config.concurrency)
            .await?;
        let task = tokio::spawn(run_supervised_consumer(
            queue.to_string(),
            config.clone(),
            adapter,
            self.invoker.clone(),
            self.asked.clone(),
            receiver,
        ));
        Ok(ConsumerHandle { task })
    }

    async fn restore_definition(
        &self,
        adapter: Arc<dyn QueueAdapter>,
        queue: &str,
        previous: Option<&FunctionQueueConfig>,
    ) -> anyhow::Result<()> {
        match previous {
            Some(config) => self.setup_consumer(adapter, queue, config).await,
            None => forget_function_queue(adapter, queue).await,
        }
    }

    async fn restore_definitions(
        &self,
        adapter: Arc<dyn QueueAdapter>,
        previous: &BTreeMap<String, FunctionQueueConfig>,
        attempted: &BTreeMap<String, FunctionQueueConfig>,
    ) -> anyhow::Result<()> {
        for name in attempted.keys() {
            if !previous.contains_key(name) {
                forget_function_queue(adapter.clone(), name).await?;
            }
        }
        self.setup_consumers(adapter, previous).await
    }

    async fn forget_removed_definitions(
        &self,
        adapter: Arc<dyn QueueAdapter>,
        previous: &BTreeMap<String, FunctionQueueConfig>,
        next: &BTreeMap<String, FunctionQueueConfig>,
    ) -> anyhow::Result<()> {
        for name in previous.keys() {
            if !next.contains_key(name) {
                forget_function_queue(adapter.clone(), name).await?;
            }
        }
        Ok(())
    }

    async fn stop_consumer(
        &self,
        adapter: Arc<dyn QueueAdapter>,
        name: &str,
        handle: ConsumerHandle,
    ) -> anyhow::Result<()> {
        handle.abort_task().await;
        if let Some(queues) = adapter.function_queues() {
            queues.stop_function_queue_consumer(name).await?;
        }
        Ok(())
    }

    async fn replace_consumer(&self, name: String, handle: ConsumerHandle) -> anyhow::Result<()> {
        let previous = self.consumers.lock().await.remove(&name);
        if let Some(previous) = previous {
            let adapter = self.adapter.current().await;
            self.stop_consumer(adapter, &name, previous).await?;
        }
        self.consumers.lock().await.insert(name, handle);
        Ok(())
    }

    async fn replace_all_consumers(&self, pending: PendingConsumers) -> anyhow::Result<()> {
        let previous = std::mem::replace(&mut *self.consumers.lock().await, pending);
        if previous.is_empty() {
            return Ok(());
        }
        let adapter = self.adapter.current().await;
        for (name, handle) in previous {
            self.stop_consumer(adapter.clone(), &name, handle).await?;
        }
        Ok(())
    }

    async fn stop_all_consumers(&self, adapter: Arc<dyn QueueAdapter>) -> anyhow::Result<()> {
        let consumers = std::mem::take(&mut *self.consumers.lock().await);
        let mut errors = Vec::new();
        for (name, handle) in consumers {
            if let Err(error) = self.stop_consumer(adapter.clone(), &name, handle).await {
                errors.push(format!("{name}: {error}"));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            anyhow::bail!(errors.join("; "))
        }
    }
}

fn function_queues(adapter: Arc<dyn QueueAdapter>) -> anyhow::Result<Arc<dyn FunctionQueues>> {
    adapter
        .function_queues()
        .ok_or_else(|| anyhow::anyhow!("Redis does not support durable function queues"))
}

/// An adapter with no function queues has no definition to forget.
async fn forget_function_queue(adapter: Arc<dyn QueueAdapter>, queue: &str) -> anyhow::Result<()> {
    if let Some(queues) = adapter.function_queues() {
        queues.forget_function_queue(queue).await?;
    }
    Ok(())
}

pub(crate) const RECONNECT_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

async fn run_supervised_consumer(
    queue: String,
    config: FunctionQueueConfig,
    adapter: Arc<dyn FunctionQueues>,
    invoker: Arc<dyn Invoker>,
    asked: Asked,
    mut receiver: mpsc::Receiver<QueueMessage>,
) {
    loop {
        run_consumer(
            queue.clone(),
            config.clone(),
            adapter.clone(),
            invoker.clone(),
            asked.clone(),
            receiver,
        )
        .await;

        tracing::warn!(queue = %queue, "function queue consumer stream closed; reconnecting");
        let mut backoff_ms = CONSUMER_RECONNECT_INITIAL_MS;
        receiver = loop {
            tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
            match adapter
                .consume_function_queue(&queue, config.concurrency)
                .await
            {
                Ok(next) => break next,
                Err(error) => {
                    backoff_ms = backoff_ms.saturating_mul(2).min(CONSUMER_RECONNECT_MAX_MS);
                    tracing::error!(queue = %queue, error = %error, retry_in_ms = backoff_ms, "function queue consumer reconnect failed");
                }
            }
        };
    }
}

async fn run_consumer(
    queue: String,
    config: FunctionQueueConfig,
    adapter: Arc<dyn FunctionQueues>,
    invoker: Arc<dyn Invoker>,
    asked: Asked,
    receiver: tokio::sync::mpsc::Receiver<QueueMessage>,
) {
    if config.r#type == "fifo" {
        run_grouped_fifo(
            queue,
            config,
            FIFO_GROUP_IDLE,
            adapter,
            invoker,
            asked,
            receiver,
        )
        .await;
    } else {
        run_concurrent(queue, config, adapter, invoker, asked, receiver).await;
    }
}

async fn run_concurrent(
    queue: String,
    config: FunctionQueueConfig,
    adapter: Arc<dyn FunctionQueues>,
    invoker: Arc<dyn Invoker>,
    asked: Asked,
    mut receiver: mpsc::Receiver<QueueMessage>,
) {
    let active = Arc::new(Semaphore::new(config.concurrency as usize));
    let mut tasks = tokio::task::JoinSet::new();

    while let Some(message) = receiver.recv().await {
        asked.note(&queue, &message.function_id);
        let queue_name = queue.clone();
        let adapter = adapter.clone();
        let invoker = invoker.clone();
        let asked = asked.clone();
        let active = active.clone();
        let max_retries = config.max_retries;
        let timeout_ms = config.timeout_ms;
        let redeliver_on_engine_restart = config.redeliver_on_engine_restart;
        tasks.spawn(async move {
            process_standard_message(
                &queue_name,
                max_retries,
                timeout_ms,
                redeliver_on_engine_restart,
                active,
                adapter,
                invoker,
                &asked,
                message,
            )
            .await;
        });

        reap_finished(&queue, &mut tasks);
    }

    // A normal receiver close drains work already accepted by this runtime.
    while tasks.join_next().await.is_some() {}
}

/// How long a FIFO group's task waits for its next message before it ends.
const FIFO_GROUP_IDLE: Duration = Duration::from_secs(60);

/// The running task of one FIFO group, as [`run_grouped_fifo`] sees it.
struct FifoGroup {
    sender: mpsc::UnboundedSender<QueueMessage>,
    /// How many messages the task was given.
    given: u64,
}

/// Runs the messages of one group in order and different groups side by side,
/// each group in a task of its own.
///
/// A task never ends by itself. After `idle` without a message it says how many
/// it has handled, and this loop, the only one that gives it messages, lets it
/// go when that is all of them. A task that ended by itself could end while a
/// message was on its way to it, and that message was never run, acked or
/// retried until the worker restarted.
async fn run_grouped_fifo(
    queue: String,
    config: FunctionQueueConfig,
    idle: Duration,
    adapter: Arc<dyn FunctionQueues>,
    invoker: Arc<dyn Invoker>,
    asked: Asked,
    mut receiver: mpsc::Receiver<QueueMessage>,
) {
    let active = Arc::new(Semaphore::new(config.concurrency as usize));
    let mut groups: HashMap<String, FifoGroup> = HashMap::new();
    let (idle_tx, mut idle_rx) = mpsc::unbounded_channel::<(String, u64)>();
    let mut tasks = tokio::task::JoinSet::new();

    loop {
        tokio::select! {
            message = receiver.recv() => {
                let Some(mut message) = message else { break };
                asked.note(&queue, &message.function_id);
                let group = match group_key(&message.data, config.message_group_field.as_deref()) {
                    Ok(group) => group,
                    Err(err) => {
                        tracing::warn!(queue = %queue, error = %err, "function queue message has no FIFO group");
                        adapter
                            .note_failures(
                                &queue,
                                message.delivery_id,
                                vec![Delivery::begin().failed(&err)],
                            )
                            .await;
                        if let Err(nack_err) = adapter
                            .nack_function_queue(
                                &queue,
                                message.delivery_id,
                                message.attempt,
                                config.max_retries,
                            )
                            .await
                        {
                            tracing::error!(queue = %queue, error = %nack_err, "failed to nack invalid FIFO message");
                        }
                        continue;
                    }
                };

                adapter
                    .note_stage(&queue, message.delivery_id, Stage::Behind)
                    .await;
                if let Some(running) = groups.get_mut(&group) {
                    match running.sender.send(message) {
                        Ok(()) => {
                            running.given += 1;
                            continue;
                        }
                        // Its task panicked: a new one takes the message.
                        Err(mpsc::error::SendError(returned)) => message = returned,
                    }
                }

                let (sender, mut group_rx) = mpsc::unbounded_channel();
                // A fresh channel cannot be closed before its receiver is moved
                // into the task.
                let _ = sender.send(message);
                groups.insert(group.clone(), FifoGroup { sender, given: 1 });

                let queue_name = queue.clone();
                let adapter = adapter.clone();
                let invoker = invoker.clone();
                let asked = asked.clone();
                let active = active.clone();
                let idle_tx = idle_tx.clone();
                let max_retries = config.max_retries;
                let backoff_ms = config.backoff_ms;
                let timeout_ms = config.timeout_ms;
                let redeliver_on_engine_restart = config.redeliver_on_engine_restart;
                tasks.spawn(async move {
                    let mut handled = 0;
                    loop {
                        let next = match tokio::time::timeout(idle, group_rx.recv()).await {
                            Ok(next) => next,
                            Err(_) => {
                                let _ = idle_tx.send((group.clone(), handled));
                                group_rx.recv().await
                            }
                        };
                        let Some(message) = next else { break };
                        process_fifo_message(
                            &queue_name,
                            max_retries,
                            backoff_ms,
                            timeout_ms,
                            redeliver_on_engine_restart,
                            active.clone(),
                            adapter.clone(),
                            invoker.clone(),
                            &asked,
                            message,
                        )
                        .await;
                        handled += 1;
                    }
                });
            }
            Some((group, handled)) = idle_rx.recv() => {
                // Unequal: a message is on its way to the task, which says so
                // again once it is idle again.
                if groups.get(&group).is_some_and(|running| running.given == handled) {
                    groups.remove(&group);
                }
            }
            Some(result) = tasks.join_next(), if !tasks.is_empty() => {
                if let Err(err) = result {
                    tracing::error!(queue = %queue, error = %err, "FIFO group task failed");
                    groups.retain(|_, running| !running.sender.is_closed());
                }
            }
        }
    }

    // Closing every sender lets the group tasks finish their ordered backlog.
    groups.clear();
    while tasks.join_next().await.is_some() {}
}

fn reap_finished(queue: &str, tasks: &mut tokio::task::JoinSet<()>) {
    while let Some(result) = tasks.try_join_next() {
        if let Err(err) = result {
            tracing::error!(queue = %queue, error = %err, "function queue task failed");
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn process_standard_message(
    queue: &str,
    max_retries: u32,
    timeout_ms: u64,
    redeliver_on_engine_restart: bool,
    active: Arc<Semaphore>,
    adapter: Arc<dyn FunctionQueues>,
    invoker: Arc<dyn Invoker>,
    asked: &Asked,
    message: QueueMessage,
) {
    if !wait_for_function(&invoker, &adapter, asked, queue, &message).await {
        hand_back(queue, &adapter, &message).await;
        return;
    }
    let _permit = active.acquire_owned().await;
    let _permit = _permit.expect("the semaphore is never closed");
    adapter
        .note_stage(queue, message.delivery_id, Stage::Runs)
        .await;
    let delivery = Delivery::begin();
    let result = invoke_message_with_restart_policy(
        queue,
        &invoker,
        &adapter,
        asked,
        &message,
        message.attempt,
        timeout_ms,
        redeliver_on_engine_restart,
    )
    .await;
    let operation = if let Err(error) = &result {
        adapter
            .note_failures(queue, message.delivery_id, vec![delivery.failed(error)])
            .await;
        adapter
            .nack_function_queue(queue, message.delivery_id, message.attempt, max_retries)
            .await
    } else {
        adapter.ack_function_queue(queue, message.delivery_id).await
    };
    if let Err(err) = operation {
        tracing::error!(queue = %queue, function_id = %message.function_id, error = %err, "function queue acknowledgement failed");
    }
}

#[allow(clippy::too_many_arguments)]
async fn process_fifo_message(
    queue: &str,
    max_retries: u32,
    backoff_ms: u64,
    timeout_ms: u64,
    redeliver_on_engine_restart: bool,
    active: Arc<Semaphore>,
    adapter: Arc<dyn FunctionQueues>,
    invoker: Arc<dyn Invoker>,
    asked: &Asked,
    message: QueueMessage,
) {
    let mut attempt = message.attempt;
    // Kept here until the job is settled: it is retried in place.
    let mut failed = Vec::new();
    loop {
        if !wait_for_function(&invoker, &adapter, asked, queue, &message).await {
            hand_back(queue, &adapter, &message).await;
            return;
        }
        let permit = active.clone().acquire_owned().await;
        let permit = permit.expect("the semaphore is never closed");
        adapter
            .note_stage(queue, message.delivery_id, Stage::Runs)
            .await;
        let delivery = Delivery::begin();
        let result = invoke_message_with_restart_policy(
            queue,
            &invoker,
            &adapter,
            asked,
            &message,
            attempt,
            timeout_ms,
            redeliver_on_engine_restart,
        )
        .await;
        drop(permit);
        let Err(error) = result else {
            if let Err(err) = adapter.ack_function_queue(queue, message.delivery_id).await {
                tracing::error!(queue = %queue, function_id = %message.function_id, error = %err, "function queue acknowledgement failed");
            }
            return;
        };
        tries::note(&mut failed, [delivery.failed(&error)]);

        if attempt >= max_retries {
            adapter
                .note_failures(queue, message.delivery_id, failed)
                .await;
            if let Err(err) = adapter
                .nack_function_queue(queue, message.delivery_id, max_retries, max_retries)
                .await
            {
                tracing::error!(queue = %queue, function_id = %message.function_id, error = %err, "function queue acknowledgement failed");
            }
            return;
        }

        attempt = attempt.saturating_add(1);
        let delay_ms = retry_backoff_ms(backoff_ms, attempt);
        tracing::warn!(
            queue = %queue,
            function_id = %message.function_id,
            attempt,
            delay_ms,
            "FIFO function queue invocation failed; retrying in place"
        );
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
    }
}

/// Only queues that explicitly declare their consumer checkpoint-safe may
/// re-deliver inside one queue attempt after an engine restart. Other queues
/// retain their normal timeout, retry, and DLQ semantics.
#[allow(clippy::too_many_arguments)]
async fn invoke_message_with_restart_policy(
    queue: &str,
    invoker: &Arc<dyn Invoker>,
    adapter: &Arc<dyn FunctionQueues>,
    asked: &Asked,
    message: &QueueMessage,
    attempt: u32,
    timeout_ms: u64,
    redeliver_on_engine_restart: bool,
) -> Result<Option<Value>, String> {
    if !redeliver_on_engine_restart {
        return invoke_message(queue, invoker, message, attempt, timeout_ms).await;
    }

    invoke_checkpointed_message_across_engine_restarts(
        queue, invoker, adapter, asked, message, attempt, timeout_ms,
    )
    .await
}

/// Replace a stranded checkpoint-safe invocation after an engine restart.
/// The loop is deliberately bounded; repeated restarts fall back to the
/// queue's ordinary nack/retry budget instead of pinning a FIFO group forever.
async fn invoke_checkpointed_message_across_engine_restarts(
    queue: &str,
    invoker: &Arc<dyn Invoker>,
    adapter: &Arc<dyn FunctionQueues>,
    asked: &Asked,
    message: &QueueMessage,
    attempt: u32,
    timeout_ms: u64,
) -> Result<Option<Value>, String> {
    let mut redeliveries = 0u32;
    loop {
        // Subscribe to engine changes BEFORE sampling the baseline: a restart
        // landing between the sample and the watch still wakes the watch.
        let changes = invoker.engine_changes();
        // Capture the current epoch before starting this invocation. A
        // process-global epoch is unsafe here: after an idle engine restart it
        // would make the first post-restart delivery look interrupted.
        let Some(baseline) = invoker.connection_epoch().await? else {
            return invoke_message(queue, invoker, message, attempt, timeout_ms).await;
        };
        tokio::select! {
            result = invoke_message(queue, invoker, message, attempt, timeout_ms) => return result,
            () = invoker.connection_lost_since(baseline, changes) => {
                if redeliveries >= MAX_RESTART_REDELIVERIES {
                    return Err(format!(
                        "{} crossed more than {MAX_RESTART_REDELIVERIES} engine restarts in one queue attempt",
                        message.function_id
                    ));
                }
                redeliveries += 1;
                tracing::warn!(
                    queue = %queue,
                    function_id = %message.function_id,
                    redeliveries,
                    "engine connection lost with the invocation in flight; holding until the target re-registers, then re-invoking"
                );
                // In flight here: hold until the target is back, even when jobs run in the worker.
                while !wait_for_function(invoker, adapter, asked, queue, message).await {}
                adapter
                    .note_stage(queue, message.delivery_id, Stage::Runs)
                    .await;
            }
        }
    }
}

async fn invoke_message(
    queue: &str,
    invoker: &Arc<dyn Invoker>,
    message: &QueueMessage,
    attempt: u32,
    timeout_ms: u64,
) -> Result<Option<Value>, String> {
    let baggage = message.baggage.as_deref().and_then(scrub_relevance_tags);
    let span = tracing::info_span!(
        "function_queue_job",
        queue = %queue,
        function_id = %message.function_id,
        attempt,
        "messaging.system" = "queue",
        "messaging.destination.name" = %queue,
        "messaging.operation.type" = "process",
        "iii.tag.kind" = "queue.process",
    );
    if message.traceparent.is_some() || baggage.is_some() {
        use tracing_opentelemetry::OpenTelemetrySpanExt;

        let parent = iii_helpers::observability::extract_context(
            message.traceparent.as_deref(),
            baggage.as_deref(),
        );
        if let Err(error) = span.set_parent(parent) {
            tracing::warn!(queue = %queue, error = %error, "failed to attach queue trace context");
        }
    }
    invoker
        .call_with_timeout(
            &message.function_id,
            message.data.clone(),
            timeout_ms,
            message.namespace.as_deref().unwrap_or(DEFAULT_NAMESPACE),
        )
        .instrument(span)
        .await
}

/// Remove the publisher scope's display identity before starting the queue
/// delivery scope. Lineage fields such as session, message, and target
/// function remain available to the consumer.
fn scrub_relevance_tags(header: &str) -> Option<String> {
    const SCRUBBED: [&str; 2] = ["iii.tag.kind", "iii.tag.display_name"];
    let kept: Vec<&str> = header
        .split(',')
        .filter(|entry| {
            let key = entry.split(['=', ';']).next().unwrap_or("").trim();
            !SCRUBBED.contains(&key)
        })
        .collect();
    if kept.is_empty() {
        None
    } else {
        Some(kept.join(","))
    }
}

/// Hold a delivery until its target is registered. Event-driven: the
/// availability check runs once up front and then once per engine registry
/// change (`engine::on-functions-changed` / `engine::on-workers-changed`, see
/// [`crate::subscribers::EngineEvents`]), never on a timer, with one exception:
/// a check that failed (`Err`, such as a probe timeout) says nothing about the
/// registry, and the target may already be registered with no further change
/// coming, so it is retried after at most [`AVAILABILITY_RECHECK_AFTER`]. The
/// change subscription is taken before the first check, so a registration
/// landing between a negative check and the wait is not missed. There is no
/// overall deadline: a restored job waits as long as its worker takes to boot,
/// without spending retry budget.
///
/// Where other workers take the same jobs ([`FunctionQueues::shared`]), an
/// invoker that [hands back](Invoker::hands_back_unavailable) unavailable ones
/// (`run_jobs_in: worker`) re-checks once, after one engine change or
/// [`HAND_BACK_AFTER`], and gets `false` when the target is still missing: the
/// caller gives the job back to the broker for another worker.
///
/// Held, the job counts as waiting, and `asked` knows for which function; the
/// caller says when it runs.
async fn wait_for_function(
    invoker: &Arc<dyn Invoker>,
    adapter: &Arc<dyn FunctionQueues>,
    asked: &Asked,
    queue: &str,
    message: &QueueMessage,
) -> bool {
    let function_id = message.function_id.as_str();
    let namespace = message.namespace.as_deref().unwrap_or(DEFAULT_NAMESPACE);
    let mut changes = invoker.engine_changes();
    let gives_back = adapter.shared().is_some() && invoker.hands_back_unavailable();
    let mut waiting = false;
    let mut missed: Option<Missed> = None;
    loop {
        let check_failed = match invoker.function_available(function_id, namespace).await {
            Ok(true) => {
                if waiting {
                    tracing::info!(queue = %queue, function_id = %function_id, "function queue target became available");
                }
                if let Some(missed) = missed {
                    missed.there();
                }
                return true;
            }
            Ok(false) => {
                if !waiting {
                    tracing::info!(queue = %queue, function_id = %function_id, "function queue target is not registered yet; holding delivery");
                }
                // One given back may have its function in another worker.
                if missed.is_none() && !gives_back {
                    missed = Some(asked.miss(queue, function_id));
                }
                false
            }
            Err(error) => {
                if !waiting {
                    tracing::warn!(queue = %queue, function_id = %function_id, error = %error, "cannot check function queue target availability; holding delivery");
                }
                true
            }
        };
        if !waiting {
            waiting = true;
            adapter
                .note_stage(queue, message.delivery_id, Stage::Held)
                .await;
        }
        if gives_back {
            let _ = tokio::time::timeout(HAND_BACK_AFTER, changes.changed()).await;
            return invoker.function_available(function_id, namespace).await == Ok(true);
        }
        if check_failed {
            let _ = tokio::time::timeout(AVAILABILITY_RECHECK_AFTER, changes.changed()).await;
        } else {
            changes.changed().await;
        }
    }
}

/// How long a held delivery waits for an engine change after a failed availability check.
const AVAILABILITY_RECHECK_AFTER: Duration = Duration::from_secs(5);

/// How long a worker keeps a job whose function it does not host before giving it back.
// ponytail: a job that no live worker hosts bounces about once a second per worker; route jobs
// by function (a queue per function) if that load ever matters.
const HAND_BACK_AFTER: Duration = Duration::from_secs(1);

/// Return a job to the broker, unspent, for a worker that hosts its function.
async fn hand_back(queue: &str, adapter: &Arc<dyn FunctionQueues>, message: &QueueMessage) {
    tracing::debug!(queue = %queue, function_id = %message.function_id, "function not registered in this worker's namespace; handing the job back");
    if let Some(broker) = adapter.shared()
        && let Err(err) = broker.give_back(queue, message.delivery_id).await
    {
        tracing::error!(queue = %queue, function_id = %message.function_id, error = %err, "function queue hand-back failed");
    }
}

fn retry_backoff_ms(base_ms: u64, attempt: u32) -> u64 {
    let factor = 1u64
        .checked_shl(attempt.saturating_sub(1).min(63))
        .unwrap_or(u64::MAX);
    base_ms.saturating_mul(factor)
}

fn result_summary<T, E: std::fmt::Display>(result: &Result<T, E>) -> String {
    match result {
        Ok(_) => "ok".to_string(),
        Err(error) => error.to_string(),
    }
}

fn validate_queue_updates(
    adapter_name: &str,
    previous: &BTreeMap<String, FunctionQueueConfig>,
    next: &BTreeMap<String, FunctionQueueConfig>,
) -> Result<(), String> {
    for (name, config) in next {
        validate_queue_update(adapter_name, name, previous.get(name), config)?;
    }
    Ok(())
}

fn validate_queue_update(
    adapter_name: &str,
    queue: &str,
    previous: Option<&FunctionQueueConfig>,
    next: &FunctionQueueConfig,
) -> Result<(), String> {
    if adapter_name == "rabbitmq"
        && previous.is_some_and(|previous| previous.max_priority != next.max_priority)
    {
        return Err(format!(
            "RabbitMQ queue '{queue}' max_priority cannot be changed in place; delete and recreate its broker topology first"
        ));
    }
    Ok(())
}

fn group_key(data: &Value, field: Option<&str>) -> Result<String, String> {
    let field = field.ok_or_else(|| "fifo queue requires message_group_field".to_string())?;
    let value = data
        .get(field)
        .ok_or_else(|| format!("payload is missing message group field '{field}'"))?;
    match value {
        Value::String(value) if !value.is_empty() => Ok(value.clone()),
        Value::Number(value) => Ok(value.to_string()),
        _ => Err(format!(
            "message group field '{field}' must be a non-empty string or number"
        )),
    }
}

fn priority_from_data(data: &Value, field: Option<&str>) -> Option<u8> {
    field
        .and_then(|field| data.get(field))
        .and_then(Value::as_u64)
        .and_then(|priority| u8::try_from(priority).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_invoker::{TestInvoker, test_invoker};
    use async_trait::async_trait;
    use serde_json::json;
    use std::sync::Mutex as StdMutex;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    use crate::store::TopicStats;
    use crate::subscribers::EngineChanges;

    type PublishedMessage = (
        String,
        String,
        Value,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    );

    #[derive(Default)]
    struct RecordingAdapter {
        acked: StdMutex<Vec<u64>>,
        nacked: StdMutex<Vec<(u64, u32, u32)>>,
        published: StdMutex<Vec<PublishedMessage>>,
        /// Set: a consumer that starts publishes a message here first.
        publishes_into: StdMutex<Option<Arc<SwappableAdapter>>>,
        /// The subscribes and publishes of this adapter, in their order.
        topic_calls: StdMutex<Vec<&'static str>>,
    }

    #[async_trait]
    impl QueueAdapter for RecordingAdapter {
        fn function_queues(
            self: std::sync::Arc<Self>,
        ) -> Option<std::sync::Arc<dyn crate::adapter::FunctionQueues>> {
            Some(self)
        }

        async fn list_topics(&self) -> anyhow::Result<Vec<crate::adapter::TopicInfo>> {
            Ok(vec![])
        }

        async fn enqueue(
            &self,
            _topic: &str,
            _data: Value,
            _traceparent: Option<String>,
            _baggage: Option<String>,
        ) -> anyhow::Result<()> {
            self.topic_calls.lock().unwrap().push("publish");
            Ok(())
        }

        async fn subscribe(
            &self,
            _topic: &str,
            _id: &str,
            _subscriber: crate::subscribers::Subscriber,
            _queue_config: Option<crate::subscriber_config::SubscriberQueueConfig>,
        ) {
            self.topic_calls.lock().unwrap().push("subscribe");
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

        async fn topic_stats(&self, _topic: &str) -> anyhow::Result<TopicStats> {
            Ok(TopicStats::default())
        }

        async fn shutdown(&self) {}
    }

    #[allow(clippy::too_many_arguments)]
    #[async_trait::async_trait]
    impl crate::adapter::FunctionQueues for RecordingAdapter {
        async fn note_stage(&self, _: &str, _: u64, _: crate::adapter::Stage) {}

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
            let publishes_into = self.publishes_into.lock().unwrap().clone();
            if let Some(live) = publishes_into {
                live.enqueue("orders", Value::Null, None, None).await?;
                return Ok(mpsc::channel(1).1);
            }
            anyhow::bail!("function queue consumption is not supported by this adapter")
        }

        async fn publish_to_function_queue(
            &self,
            queue_name: &str,
            function_id: &str,
            data: Value,
            message_id: &str,
            _max_retries: u32,
            _backoff_ms: u64,
            traceparent: Option<String>,
            baggage: Option<String>,
            namespace: Option<String>,
            _priority: Option<u8>,
        ) -> anyhow::Result<()> {
            self.published.lock().unwrap().push((
                queue_name.to_string(),
                function_id.to_string(),
                data,
                message_id.to_string(),
                traceparent,
                baggage,
                namespace,
            ));
            Ok(())
        }

        async fn ack_function_queue(
            &self,
            _queue_name: &str,
            delivery_id: u64,
        ) -> anyhow::Result<()> {
            self.acked.lock().unwrap().push(delivery_id);
            Ok(())
        }

        async fn nack_function_queue(
            &self,
            _queue_name: &str,
            delivery_id: u64,
            attempt: u32,
            max_retries: u32,
        ) -> anyhow::Result<()> {
            self.nacked
                .lock()
                .unwrap()
                .push((delivery_id, attempt, max_retries));
            Ok(())
        }

        async fn stop_function_queue_consumer(&self, _: &str) -> anyhow::Result<()> {
            Ok(())
        }

        async fn forget_function_queue(&self, _: &str) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct TimingInvoker {
        events: StdMutex<Vec<String>>,
    }

    #[async_trait]
    impl TestInvoker for TimingInvoker {
        async fn call(&self, _function_id: &str, payload: Value) -> Result<Option<Value>, String> {
            let session = payload["session_id"].as_str().unwrap();
            let sequence = payload["sequence"].as_u64().unwrap();
            let label = format!("{session}:{sequence}");
            self.events.lock().unwrap().push(format!("start:{label}"));
            tokio::time::sleep(Duration::from_millis(
                payload["delay_ms"].as_u64().unwrap_or_default(),
            ))
            .await;
            self.events.lock().unwrap().push(format!("end:{label}"));
            Ok(None)
        }
    }
    test_invoker!(TimingInvoker);

    struct FailingInvoker {
        calls: AtomicUsize,
        failures: usize,
    }

    #[async_trait]
    impl TestInvoker for FailingInvoker {
        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            if call < self.failures {
                Err("expected failure".to_string())
            } else {
                Ok(None)
            }
        }
    }
    test_invoker!(FailingInvoker);

    /// First call pends forever (the invocation stranded by an engine crash);
    /// `connection_lost` resolves exactly once, after that call has started;
    /// every later call succeeds. Mirrors the issue-507 SIGKILL-and-respawn
    /// window as seen by the consumer loop.
    #[derive(Default)]
    struct CrashOnceInvoker {
        calls: AtomicUsize,
        first_call_started: tokio::sync::Notify,
        lost_fired: std::sync::atomic::AtomicBool,
    }

    #[async_trait]
    impl TestInvoker for CrashOnceInvoker {
        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                self.first_call_started.notify_one();
                std::future::pending::<()>().await;
            }
            Ok(None)
        }

        async fn connection_epoch(&self) -> Result<Option<u64>, String> {
            Ok(Some(if self.lost_fired.load(Ordering::SeqCst) {
                2
            } else {
                1
            }))
        }

        async fn connection_lost_since(&self, baseline: u64, _changes: EngineChanges) {
            if baseline == 1 && !self.lost_fired.load(Ordering::SeqCst) {
                self.first_call_started.notified().await;
                self.lost_fired.store(true, Ordering::SeqCst);
                return;
            }
            std::future::pending::<()>().await
        }
    }
    test_invoker!(CrashOnceInvoker);

    #[derive(Default)]
    struct RestartSignalButSuccessfulInvoker {
        calls: AtomicUsize,
    }

    #[async_trait]
    impl TestInvoker for RestartSignalButSuccessfulInvoker {
        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(20)).await;
            Ok(None)
        }

        async fn connection_epoch(&self) -> Result<Option<u64>, String> {
            Ok(Some(1))
        }

        async fn connection_lost_since(&self, _baseline: u64, _changes: EngineChanges) {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }
    test_invoker!(RestartSignalButSuccessfulInvoker);

    #[derive(Default)]
    struct AlwaysRestartingInvoker {
        calls: AtomicUsize,
        called: tokio::sync::Notify,
    }

    #[async_trait]
    impl TestInvoker for AlwaysRestartingInvoker {
        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.called.notify_waiters();
            std::future::pending::<Result<Option<Value>, String>>().await
        }

        async fn connection_epoch(&self) -> Result<Option<u64>, String> {
            Ok(Some(self.calls.load(Ordering::SeqCst) as u64 + 1))
        }

        async fn connection_lost_since(&self, baseline: u64, _changes: EngineChanges) {
            loop {
                let called = self.called.notified();
                tokio::pin!(called);
                called.as_mut().enable();
                if self.calls.load(Ordering::SeqCst) >= baseline as usize {
                    return;
                }
                called.await;
            }
        }
    }
    test_invoker!(AlwaysRestartingInvoker);

    #[derive(Default)]
    struct TimeoutRecordingInvoker {
        timeout_ms: AtomicU64,
        invocation_namespace: StdMutex<Option<String>>,
        availability_namespace: StdMutex<Option<String>>,
    }

    #[async_trait]
    impl TestInvoker for TimeoutRecordingInvoker {
        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            Ok(None)
        }

        async fn call_with_timeout(
            &self,
            _function_id: &str,
            _payload: Value,
            timeout_ms: u64,
            namespace: &str,
        ) -> Result<Option<Value>, String> {
            self.timeout_ms.store(timeout_ms, Ordering::SeqCst);
            *self.invocation_namespace.lock().unwrap() = Some(namespace.to_string());
            Ok(None)
        }

        async fn function_available(
            &self,
            _function_id: &str,
            namespace: &str,
        ) -> Result<bool, String> {
            *self.availability_namespace.lock().unwrap() = Some(namespace.to_string());
            Ok(true)
        }
    }
    test_invoker!(TimeoutRecordingInvoker);

    /// Target availability flips only when a test says so; every check is
    /// counted and the engine-change feed is driven by hand.
    #[derive(Default)]
    struct AppearingTargetInvoker {
        available: std::sync::atomic::AtomicBool,
        /// Register the target (and fire its change event) while the first
        /// availability check is in flight, after it already read "missing".
        register_during_first_check: bool,
        checks: AtomicUsize,
        events: crate::subscribers::EngineEvents,
    }

    #[async_trait]
    impl TestInvoker for AppearingTargetInvoker {
        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            Ok(None)
        }

        fn engine_changes(&self) -> EngineChanges {
            self.events.subscribe()
        }

        async fn function_available(
            &self,
            _function_id: &str,
            _namespace: &str,
        ) -> Result<bool, String> {
            let check = self.checks.fetch_add(1, Ordering::SeqCst);
            let available = self.available.load(Ordering::SeqCst);
            if self.register_during_first_check && check == 0 {
                self.available.store(true, Ordering::SeqCst);
                self.events.notify();
            }
            Ok(available)
        }
    }
    test_invoker!(AppearingTargetInvoker);

    async fn hold(invoker: &Arc<dyn Invoker>) -> bool {
        let adapter: Arc<dyn FunctionQueues> = Arc::new(RecordingAdapter::default());
        let message = message(1, "s1", 1, 0);
        wait_for_function(invoker, &adapter, &Asked::default(), "turns", &message).await
    }

    // A delivery held for an unregistered target re-checks once per engine
    // change and never on a timer: hours of virtual time without a change
    // cost no extra check.
    #[tokio::test(start_paused = true)]
    async fn held_delivery_rechecks_once_per_engine_change_never_on_a_timer() {
        let concrete = Arc::new(AppearingTargetInvoker::default());
        let invoker: Arc<dyn Invoker> = concrete.clone();
        let held = tokio::spawn(async move { hold(&invoker).await });
        let idle_hour = || tokio::time::sleep(Duration::from_secs(3600));

        idle_hour().await;
        assert_eq!(concrete.checks.load(Ordering::SeqCst), 1);
        assert!(!held.is_finished());

        // A change that does not register the target: exactly one re-check.
        concrete.events.notify();
        idle_hour().await;
        assert_eq!(concrete.checks.load(Ordering::SeqCst), 2);
        assert!(!held.is_finished());

        // Registered but not yet announced: still held, still no timer check.
        concrete.available.store(true, Ordering::SeqCst);
        idle_hour().await;
        assert_eq!(concrete.checks.load(Ordering::SeqCst), 2);

        concrete.events.notify();
        tokio::time::timeout(Duration::from_secs(1), held)
            .await
            .expect("the change announcing the target must release the delivery")
            .unwrap();
        assert_eq!(concrete.checks.load(Ordering::SeqCst), 3);
    }

    // The change subscription precedes the check, so a registration that
    // lands between a negative check and the wait still releases it.
    #[tokio::test(start_paused = true)]
    async fn registration_racing_the_availability_check_is_not_missed() {
        let concrete = Arc::new(AppearingTargetInvoker {
            register_during_first_check: true,
            ..AppearingTargetInvoker::default()
        });
        let invoker: Arc<dyn Invoker> = concrete.clone();
        tokio::time::timeout(Duration::from_secs(1), hold(&invoker))
            .await
            .expect("a registration racing the check must not be missed");
        assert_eq!(concrete.checks.load(Ordering::SeqCst), 2);
    }

    /// The first availability check fails the way a probe timeout does.
    #[derive(Default)]
    struct FailedFirstCheckInvoker {
        checks: AtomicUsize,
    }

    #[async_trait]
    impl TestInvoker for FailedFirstCheckInvoker {
        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            Ok(None)
        }

        async fn function_available(
            &self,
            _function_id: &str,
            _namespace: &str,
        ) -> Result<bool, String> {
            if self.checks.fetch_add(1, Ordering::SeqCst) == 0 {
                Err("availability probe timed out".to_string())
            } else {
                Ok(true)
            }
        }
    }
    test_invoker!(FailedFirstCheckInvoker);

    // One failed probe must not park a delivery until the next engine change,
    // which may be hours away. This invoker's change feed never fires.
    #[tokio::test(start_paused = true)]
    async fn failed_availability_check_is_retried_without_an_engine_change() {
        let concrete = Arc::new(FailedFirstCheckInvoker::default());
        let invoker: Arc<dyn Invoker> = concrete.clone();
        tokio::time::timeout(AVAILABILITY_RECHECK_AFTER * 2, hold(&invoker))
            .await
            .expect("a failed check must be retried on its own");
        assert_eq!(concrete.checks.load(Ordering::SeqCst), 2);
    }

    fn message_for(
        delivery_id: u64,
        function_id: &str,
        session: &str,
        sequence: u64,
        delay_ms: u64,
    ) -> QueueMessage {
        QueueMessage {
            delivery_id,
            function_id: function_id.to_string(),
            data: json!({
                "session_id": session,
                "sequence": sequence,
                "delay_ms": delay_ms,
            }),
            attempt: 0,
            message_id: Some(format!("receipt-{delivery_id}")),
            traceparent: None,
            baggage: None,
            namespace: None,
        }
    }

    fn message(delivery_id: u64, session: &str, sequence: u64, delay_ms: u64) -> QueueMessage {
        message_for(delivery_id, "harness::turn", session, sequence, delay_ms)
    }

    #[test]
    fn fifo_group_key_accepts_string_and_number() {
        assert_eq!(
            group_key(&json!({"session_id": "s1"}), Some("session_id")).unwrap(),
            "s1"
        );
        assert_eq!(
            group_key(&json!({"session_id": 42}), Some("session_id")).unwrap(),
            "42"
        );
    }

    #[test]
    fn fifo_group_key_rejects_missing_or_invalid_value() {
        assert!(group_key(&json!({}), Some("session_id")).is_err());
        assert!(group_key(&json!({"session_id": null}), Some("session_id")).is_err());
    }

    #[test]
    fn priority_is_read_from_configured_top_level_field() {
        assert_eq!(
            priority_from_data(&json!({"priority": 7}), Some("priority")),
            Some(7)
        );
        assert_eq!(
            priority_from_data(&json!({"priority": 999}), Some("priority")),
            None
        );
    }

    #[test]
    fn rabbitmq_rejects_in_place_priority_topology_changes() {
        let previous = FunctionQueueConfig {
            max_priority: Some(5),
            ..FunctionQueueConfig::default()
        };
        let next = FunctionQueueConfig {
            max_priority: Some(10),
            ..FunctionQueueConfig::default()
        };

        assert!(validate_queue_update("rabbitmq", "jobs", Some(&previous), &next).is_err());
        assert!(validate_queue_update("builtin", "jobs", Some(&previous), &next).is_ok());
    }

    #[test]
    fn provider_inputs_accept_engine_caller_metadata_but_reject_other_fields() {
        let define: DefineQueueInput = serde_json::from_value(json!({
            "queue": "harness-turn",
            "_caller_worker_id": "engine-worker"
        }))
        .unwrap();
        assert_eq!(define._caller_worker_id.as_deref(), Some("engine-worker"));

        let enqueue: EnqueueInput = serde_json::from_value(json!({
            "queue": "harness-turn",
            "function_id": "harness::turn",
            "data": {"session_id": "s1"},
            "messageReceiptId": "receipt-1",
            "namespace": "my-harness-ns",
            "traceparent": "00-0123456789abcdef0123456789abcdef-0123456789abcdef-01",
            "baggage": "iii.session.id=s1",
            "_caller_worker_id": "engine-worker"
        }))
        .unwrap();
        assert_eq!(enqueue._caller_worker_id.as_deref(), Some("engine-worker"));
        assert!(enqueue.traceparent.is_some());
        assert_eq!(enqueue.baggage.as_deref(), Some("iii.session.id=s1"));
        assert_eq!(enqueue.namespace.as_deref(), Some("my-harness-ns"));

        assert!(
            serde_json::from_value::<DefineQueueInput>(json!({
                "queue": "harness-turn",
                "unexpected": true
            }))
            .is_err()
        );
    }

    #[tokio::test]
    async fn enqueue_forwards_trace_context_to_the_adapter() {
        let adapter = Arc::new(RecordingAdapter::default());
        let swappable = Arc::new(SwappableAdapter::new(adapter.clone(), "recording"));
        let mut config = QueueConfig::default();
        config
            .queue_configs
            .insert("harness-turn".to_string(), FunctionQueueConfig::default());
        let runtime = FunctionQueueRuntime::new(
            Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9")),
            swappable,
            Arc::new(TimingInvoker::default()),
            Arc::new(tokio::sync::RwLock::new(Arc::new(config))),
            Arc::new(tokio::sync::RwLock::new(())),
        );

        let output = runtime
            .enqueue(EnqueueInput {
                queue: "harness-turn".to_string(),
                function_id: "harness::turn".to_string(),
                data: json!({"session_id": "s1"}),
                message_receipt_id: "receipt-1".to_string(),
                namespace: Some("my-harness-ns".to_string()),
                traceparent: Some(
                    "00-0123456789abcdef0123456789abcdef-0123456789abcdef-01".to_string(),
                ),
                baggage: Some("iii.session.id=s1,iii.function.id=harness%3A%3Aturn".to_string()),
                _caller_worker_id: Some("engine-worker".to_string()),
            })
            .await
            .unwrap();

        assert_eq!(output.message_receipt_id, "receipt-1");
        let published = adapter.published.lock().unwrap();
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].0, "harness-turn");
        assert_eq!(published[0].1, "harness::turn");
        assert_eq!(published[0].3, "receipt-1");
        assert!(published[0].4.is_some());
        assert_eq!(
            published[0].5.as_deref(),
            Some("iii.session.id=s1,iii.function.id=harness%3A%3Aturn")
        );
        assert_eq!(published[0].6.as_deref(), Some("my-harness-ns"));
    }

    /// A change of the adapter: the new one routes to the subscribers before it
    /// takes a publish.
    #[tokio::test]
    async fn a_new_adapter_has_the_subscribers_when_it_takes_over() {
        let live = Arc::new(SwappableAdapter::new(
            Arc::new(RecordingAdapter::default()),
            "recording",
        ));
        let runtime = FunctionQueueRuntime::new(
            Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9")),
            live.clone(),
            Arc::new(TimingInvoker::default()),
            Arc::new(tokio::sync::RwLock::new(Arc::new(QueueConfig::default()))),
            Arc::new(tokio::sync::RwLock::new(())),
        );
        let subscribers = Subscribers::new(live.clone());
        subscribers
            .register(crate::subscribers::RegisteredSubscriber {
                id: "obs-1".to_string(),
                spec: serde_json::from_value(json!({"topic": "orders"})).unwrap(),
                target: None,
            })
            .await
            .unwrap();
        let mut next = QueueConfig::default();
        next.queue_configs
            .insert("emails".to_string(), FunctionQueueConfig::default());
        let new = Arc::new(RecordingAdapter::default());
        *new.publishes_into.lock().unwrap() = Some(live);
        runtime
            .apply_config(next, Some((new.clone(), "new".to_string())), &subscribers)
            .await
            .unwrap();
        assert_eq!(*new.topic_calls.lock().unwrap(), ["subscribe", "publish"]);
    }

    /// `queue::publish` is for topics: a queue that is defined is refused on
    /// every transport, also while the adapter says that somebody listens.
    #[tokio::test]
    async fn publish_refuses_the_name_of_a_defined_queue() {
        let adapter = Arc::new(RecordingAdapter::default());
        let mut config = QueueConfig::default();
        config
            .queue_configs
            .insert("emails".to_string(), FunctionQueueConfig::default());
        let runtime = FunctionQueueRuntime::new(
            Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9")),
            Arc::new(SwappableAdapter::new(adapter, "recording")),
            Arc::new(TimingInvoker::default()),
            Arc::new(tokio::sync::RwLock::new(Arc::new(config))),
            Arc::new(tokio::sync::RwLock::new(())),
        );
        let send = |topic: &str| {
            let (runtime, topic) = (runtime.clone(), topic.to_string());
            async move {
                let data = json!({"to": "x"});
                runtime.publish(PublishInput { topic, data }).await
            }
        };
        let refused = send("emails").await.unwrap_err().to_string();
        assert!(refused.contains("not a topic"), "{refused}");
        assert!(send("orders.created").await.is_ok());

        // One that is being defined is waited for, not raced.
        let defining = runtime.apply_lock.clone().write_owned().await;
        let waiting = tokio::spawn(send("orders.created"));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiting.is_finished());
        let mut next = (**runtime.config.read().await).clone();
        next.queue_configs
            .insert("orders.created".to_string(), FunctionQueueConfig::default());
        *runtime.config.write().await = Arc::new(next);
        drop(defining);
        assert!(waiting.await.unwrap().is_err());
    }

    #[test]
    fn queue_delivery_scrubs_only_publisher_display_identity() {
        assert_eq!(
            scrub_relevance_tags(
                "iii.tag.kind=harness.turn,iii.tag.display_name=Turn,iii.tag.message=hello,iii.session.id=s1"
            )
            .as_deref(),
            Some("iii.tag.message=hello,iii.session.id=s1")
        );
        assert_eq!(scrub_relevance_tags("iii.tag.kind=harness.turn"), None);
    }

    #[tokio::test]
    async fn grouped_fifo_orders_each_session_and_runs_sessions_concurrently() {
        let adapter = Arc::new(RecordingAdapter::default());
        let invoker = Arc::new(TimingInvoker::default());
        let config = FunctionQueueConfig {
            r#type: "fifo".to_string(),
            message_group_field: Some("session_id".to_string()),
            concurrency: 2,
            ..FunctionQueueConfig::default()
        };
        let (sender, receiver) = mpsc::channel(8);
        let consumer = tokio::spawn(run_grouped_fifo(
            "harness-turn".to_string(),
            config,
            FIFO_GROUP_IDLE,
            adapter.clone(),
            invoker.clone(),
            Asked::default(),
            receiver,
        ));

        sender.send(message(1, "s1", 1, 80)).await.unwrap();
        sender.send(message(2, "s1", 2, 0)).await.unwrap();
        sender.send(message(3, "s2", 1, 0)).await.unwrap();
        drop(sender);
        tokio::time::timeout(Duration::from_secs(2), consumer)
            .await
            .expect("consumer timed out")
            .expect("consumer task failed");

        let events = invoker.events.lock().unwrap().clone();
        let position = |event: &str| events.iter().position(|item| item == event).unwrap();
        assert!(position("end:s1:1") < position("start:s1:2"));
        assert!(position("end:s2:1") < position("end:s1:1"));
        assert_eq!(adapter.acked.lock().unwrap().len(), 3);
        assert!(adapter.nacked.lock().unwrap().is_empty());
    }

    /// Messages that arrive just as their group's task goes idle all run, once
    /// and in order. The task ended by itself before: a message given to it at
    /// that moment was never run, acked or retried.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_message_that_meets_an_idle_fifo_group_is_never_lost() {
        const GROUPS: u64 = 64;
        const ROUNDS: u64 = 400;
        let adapter = Arc::new(RecordingAdapter::default());
        let invoker = Arc::new(TimingInvoker::default());
        let config = FunctionQueueConfig {
            r#type: "fifo".to_string(),
            message_group_field: Some("session_id".to_string()),
            concurrency: 64,
            ..FunctionQueueConfig::default()
        };
        let idle = Duration::from_millis(1);
        let (sender, receiver) = mpsc::channel(256);
        let consumer = tokio::spawn(run_grouped_fifo(
            "harness-turn".to_string(),
            config,
            idle,
            adapter.clone(),
            invoker.clone(),
            Asked::default(),
            receiver,
        ));

        for round in 0..ROUNDS {
            for group in 0..GROUPS {
                let id = round * GROUPS + group;
                sender
                    .send(message(id, &format!("s{group}"), round, 0))
                    .await
                    .unwrap();
            }
            tokio::time::sleep(idle).await;
        }
        drop(sender);
        tokio::time::timeout(Duration::from_secs(30), consumer)
            .await
            .expect("consumer timed out")
            .expect("consumer task failed");

        let mut acked = adapter.acked.lock().unwrap().clone();
        acked.sort_unstable();
        let missing = (GROUPS * ROUNDS) as usize - acked.len();
        assert_eq!(missing, 0, "{missing} messages were never settled");
        assert!(acked.windows(2).all(|pair| pair[0] < pair[1]), "each once");

        let events = invoker.events.lock().unwrap().clone();
        for group in 0..GROUPS {
            let of_group = events
                .iter()
                .filter(|event| event.split(':').nth(1) == Some(format!("s{group}").as_str()))
                .cloned()
                .collect::<Vec<_>>();
            let in_order = (0..ROUNDS)
                .flat_map(|n| [format!("start:s{group}:{n}"), format!("end:s{group}:{n}")])
                .collect::<Vec<_>>();
            assert_eq!(
                of_group, in_order,
                "group s{group} ran one at a time, in order"
            );
        }
    }

    /// An idle group's task ends, and the group's next message runs in a new one.
    #[tokio::test(start_paused = true)]
    async fn an_idle_fifo_group_ends_its_task_and_starts_again() {
        let adapter = Arc::new(RecordingAdapter::default());
        let config = FunctionQueueConfig {
            r#type: "fifo".to_string(),
            message_group_field: Some("session_id".to_string()),
            ..FunctionQueueConfig::default()
        };
        let (sender, receiver) = mpsc::channel(8);
        let consumer = tokio::spawn(run_grouped_fifo(
            "harness-turn".to_string(),
            config,
            FIFO_GROUP_IDLE,
            adapter.clone(),
            Arc::new(TimingInvoker::default()),
            Asked::default(),
            receiver,
        ));
        // The test's and the consumer's; each running group holds one more.
        let settle = || tokio::time::sleep(Duration::from_millis(10));
        settle().await;
        assert_eq!(Arc::strong_count(&adapter), 2);

        for (id, session) in [(1, "s1"), (2, "s2")] {
            sender.send(message(id, session, 1, 0)).await.unwrap();
        }
        settle().await;
        assert_eq!(Arc::strong_count(&adapter), 4);

        tokio::time::sleep(FIFO_GROUP_IDLE).await;
        settle().await;
        assert_eq!(Arc::strong_count(&adapter), 2, "both groups' tasks ended");

        sender.send(message(3, "s1", 2, 0)).await.unwrap();
        settle().await;
        assert_eq!(*adapter.acked.lock().unwrap(), vec![1, 2, 3]);
        drop(sender);
        consumer.await.unwrap();
    }

    #[tokio::test]
    async fn function_queue_invocation_uses_configured_timeout() {
        let adapter = Arc::new(RecordingAdapter::default());
        let invoker = Arc::new(TimeoutRecordingInvoker::default());
        let config = FunctionQueueConfig::default();
        let expected_timeout_ms = config.timeout_ms;
        let (sender, receiver) = mpsc::channel(1);
        let consumer = tokio::spawn(run_concurrent(
            "turns".to_string(),
            config,
            adapter.clone(),
            invoker.clone(),
            Asked::default(),
            receiver,
        ));

        sender.send(message(7, "s1", 1, 0)).await.unwrap();
        drop(sender);
        consumer.await.unwrap();

        assert_eq!(
            invoker.timeout_ms.load(Ordering::SeqCst),
            expected_timeout_ms
        );
        assert_eq!(
            invoker.availability_namespace.lock().unwrap().as_deref(),
            Some(DEFAULT_NAMESPACE)
        );
        assert_eq!(
            invoker.invocation_namespace.lock().unwrap().as_deref(),
            Some(DEFAULT_NAMESPACE)
        );
        assert_eq!(*adapter.acked.lock().unwrap(), vec![7]);
    }

    #[tokio::test]
    async fn function_queue_invocation_uses_message_namespace() {
        let adapter = Arc::new(RecordingAdapter::default());
        let invoker = Arc::new(TimeoutRecordingInvoker::default());
        let config = FunctionQueueConfig::default();
        let (sender, receiver) = mpsc::channel(1);
        let consumer = tokio::spawn(run_concurrent(
            "turns".to_string(),
            config,
            adapter.clone(),
            invoker.clone(),
            Asked::default(),
            receiver,
        ));

        let mut message = message(8, "s1", 1, 0);
        message.namespace = Some("my-harness-ns".to_string());
        sender.send(message).await.unwrap();
        drop(sender);
        consumer.await.unwrap();

        assert_eq!(
            invoker.availability_namespace.lock().unwrap().as_deref(),
            Some("my-harness-ns")
        );
        assert_eq!(
            invoker.invocation_namespace.lock().unwrap().as_deref(),
            Some("my-harness-ns")
        );
        assert_eq!(*adapter.acked.lock().unwrap(), vec![8]);
    }

    #[tokio::test]
    async fn fifo_reinvokes_after_engine_connection_loss_without_burning_attempts() {
        let adapter = Arc::new(RecordingAdapter::default());
        let invoker = Arc::new(CrashOnceInvoker::default());

        tokio::time::timeout(
            Duration::from_secs(2),
            process_fifo_message(
                "harness-turn",
                3,
                1,
                1_800_000,
                true,
                Arc::new(Semaphore::new(1)),
                adapter.clone(),
                invoker.clone(),
                &Asked::default(),
                message(13, "s1", 1, 0),
            ),
        )
        .await
        .expect("interrupted delivery must be re-invoked, not stranded");

        // The stranded first invocation is replaced by exactly one re-invoke;
        // it succeeds and acks with no nack (no retry attempt consumed).
        assert_eq!(invoker.calls.load(Ordering::SeqCst), 2);
        assert_eq!(*adapter.acked.lock().unwrap(), vec![13]);
        assert!(adapter.nacked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn standard_delivery_without_checkpoint_opt_in_uses_normal_semantics() {
        let adapter = Arc::new(RecordingAdapter::default());
        let invoker = Arc::new(RestartSignalButSuccessfulInvoker::default());

        tokio::time::timeout(
            Duration::from_secs(2),
            process_standard_message(
                "turns",
                3,
                1_800_000,
                false,
                Arc::new(Semaphore::new(1)),
                adapter.clone(),
                invoker.clone(),
                &Asked::default(),
                message_for(17, "jobs::run", "s1", 1, 0),
            ),
        )
        .await
        .expect("generic delivery should complete through normal queue semantics");

        assert_eq!(invoker.calls.load(Ordering::SeqCst), 1);
        assert_eq!(*adapter.acked.lock().unwrap(), vec![17]);
        assert!(adapter.nacked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn checkpointed_restart_redelivery_is_bounded() {
        let concrete = Arc::new(AlwaysRestartingInvoker::default());
        let invoker: Arc<dyn Invoker> = concrete.clone();
        let adapter: Arc<dyn FunctionQueues> = Arc::new(RecordingAdapter::default());
        let message = message(19, "s1", 1, 0);
        let error = invoke_checkpointed_message_across_engine_restarts(
            "harness-turn",
            &invoker,
            &adapter,
            &Asked::default(),
            &message,
            0,
            1_800_000,
        )
        .await
        .unwrap_err();

        assert!(error.contains("more than 3 engine restarts"));
        assert_eq!(
            concrete.calls.load(Ordering::SeqCst),
            MAX_RESTART_REDELIVERIES as usize + 1
        );
    }

    #[tokio::test]
    async fn fifo_retries_in_place_then_acks_without_requeueing() {
        let adapter = Arc::new(RecordingAdapter::default());
        let invoker = Arc::new(FailingInvoker {
            calls: AtomicUsize::new(0),
            failures: 2,
        });

        process_fifo_message(
            "harness-turn",
            3,
            1,
            1_800_000,
            false,
            Arc::new(Semaphore::new(1)),
            adapter.clone(),
            invoker.clone(),
            &Asked::default(),
            message(9, "s1", 1, 0),
        )
        .await;

        assert_eq!(invoker.calls.load(Ordering::SeqCst), 3);
        assert_eq!(*adapter.acked.lock().unwrap(), vec![9]);
        assert!(adapter.nacked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn fifo_exhaustion_nacks_directly_to_dlq_threshold() {
        let adapter = Arc::new(RecordingAdapter::default());
        let invoker = Arc::new(FailingInvoker {
            calls: AtomicUsize::new(0),
            failures: usize::MAX,
        });

        process_fifo_message(
            "harness-turn",
            2,
            1,
            1_800_000,
            false,
            Arc::new(Semaphore::new(1)),
            adapter.clone(),
            invoker.clone(),
            &Asked::default(),
            message(11, "s1", 1, 0),
        )
        .await;

        assert_eq!(invoker.calls.load(Ordering::SeqCst), 3);
        assert!(adapter.acked.lock().unwrap().is_empty());
        assert_eq!(*adapter.nacked.lock().unwrap(), vec![(11, 2, 2)]);
    }

    /// Fails every call, with the number of the call.
    #[derive(Default)]
    struct RefusingInvoker {
        calls: AtomicUsize,
    }

    #[async_trait]
    impl TestInvoker for RefusingInvoker {
        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            Err(format!("refused {call}"))
        }
    }
    test_invoker!(RefusingInvoker);

    /// A named queue over the builtin adapter whose function always fails,
    /// run until its one message gives up; then what `queue::dead` says of it
    /// and what `queue::replace` puts in its place.
    async fn give_up(queue_type: &str) {
        use crate::adapters::builtin::BuiltinAdapter;
        use crate::functions::{DlqMessagesInput, ReplaceInput, dlq_messages, replace};
        use crate::store::InMemoryStore;

        let invoker: Arc<dyn Invoker> = Arc::new(RefusingInvoker::default());
        let builtin = Arc::new(BuiltinAdapter::new(
            Arc::new(InMemoryStore::new()),
            invoker.clone(),
        ));
        let config = FunctionQueueConfig {
            max_retries: 2,
            backoff_ms: 1,
            r#type: queue_type.to_string(),
            message_group_field: (queue_type == "fifo").then(|| "to".to_string()),
            ..FunctionQueueConfig::default()
        };
        builtin
            .setup_function_queue("emails", &config)
            .await
            .unwrap();
        let receiver = builtin.consume_function_queue("emails", 4).await.unwrap();
        let queue = "emails".to_string();
        let consumer = if queue_type == "fifo" {
            tokio::spawn(run_grouped_fifo(
                queue,
                config.clone(),
                FIFO_GROUP_IDLE,
                builtin.clone(),
                invoker,
                Asked::default(),
                receiver,
            ))
        } else {
            tokio::spawn(run_concurrent(
                queue,
                config.clone(),
                builtin.clone(),
                invoker,
                Asked::default(),
                receiver,
            ))
        };
        builtin
            .publish_to_function_queue(
                "emails",
                "mailer::send",
                json!({"to": "casa-lume"}),
                "receipt-1",
                2,
                1,
                Some("trace".to_string()),
                None,
                None,
                None,
            )
            .await
            .unwrap();
        for _ in 0..400 {
            if builtin.dlq_count("emails").await.unwrap() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        consumer.abort();
        let adapter = Arc::new(SwappableAdapter::new(builtin.clone(), "builtin"));
        let dead = || async {
            let input = DlqMessagesInput {
                topic: "emails".to_string(),
                offset: 0,
                limit: 10,
            };
            dlq_messages(adapter.clone(), input).await.unwrap()
        };
        let message = dead().await.remove(0);
        let errors: Vec<_> = message.tries.iter().map(|t| t.error.as_str()).collect();
        assert_eq!(errors, ["refused 1", "refused 2", "refused 3"]);
        assert_eq!((message.retries, message.error.as_str()), (3, "refused 3"));
        assert!(message.sent_at.unwrap() <= message.tries[0].at);
        assert!(message.tries.is_sorted_by_key(|t| t.at));
        assert_eq!(message.failed_at, message.tries[2].failed_at());

        let fixed = ReplaceInput {
            queue: "emails".to_string(),
            message_id: message.id.clone(),
            changes: serde_json::from_value(json!([{"path": ["to"], "value": "casa-lume.com.br"}]))
                .unwrap(),
        };
        let answer = replace(adapter.clone(), Some(&config), fixed.clone())
            .await
            .unwrap();
        assert!(answer.replaced);
        assert!(dead().await.is_empty());
        // The function, its trace and its tries are the envelope's own.
        let waiting = builtin
            .waiting("emails", crate::store::Look::First(5))
            .await
            .unwrap();
        let job = &waiting.jobs[0];
        assert_eq!(job.id, message.id);
        assert_eq!(job.payload["data"], json!({"to": "casa-lume.com.br"}));
        assert_eq!(job.payload["function_id"], "mailer::send");
        assert_eq!(job.payload["traceparent"], "trace");
        assert_eq!((job.attempts, job.tries.len()), (0, 0));
        // Asked again, it changes nothing.
        let again = replace(adapter, Some(&config), fixed).await.unwrap();
        assert!(!again.replaced);
        builtin.shutdown().await;
    }

    struct Calls(Semaphore);

    impl Default for Calls {
        fn default() -> Self {
            Self(Semaphore::new(0))
        }
    }

    /// A worker that comes and goes with its function, which takes as long as
    /// the test says.
    #[derive(Default)]
    struct ComingAndGoing {
        there: std::sync::atomic::AtomicBool,
        events: crate::subscribers::EngineEvents,
        /// One call ends for each permit.
        ends: Calls,
        /// It runs jobs in its own namespace only.
        hands_back: bool,
    }

    impl ComingAndGoing {
        fn is_there(&self, there: bool) {
            self.there.store(there, Ordering::SeqCst);
            self.events.notify();
        }
    }

    #[async_trait]
    impl TestInvoker for ComingAndGoing {
        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            self.ends.0.acquire().await.unwrap().forget();
            Ok(None)
        }

        fn engine_changes(&self) -> EngineChanges {
            self.events.subscribe()
        }

        async fn function_available(&self, _: &str, _: &str) -> Result<bool, String> {
            Ok(self.there.load(Ordering::SeqCst))
        }

        fn hands_back_unavailable(&self) -> bool {
            self.hands_back
        }
    }
    test_invoker!(ComingAndGoing);

    /// What waits, what runs and since when, in the overview; what waits as
    /// the stats and the list of topics count it.
    type Counts = (Option<u64>, Option<u64>, Option<u64>, u64, u64);

    async fn counts(adapter: &Arc<SwappableAdapter>, queue: &str) -> Counts {
        use crate::overview::{OverviewInput, Recorder, overview};

        let queues = BTreeMap::from([(queue.to_string(), FunctionQueueConfig::default())]);
        let (recorder, own) = (Recorder::default(), std::collections::HashSet::new());
        let input = OverviewInput::default();
        let all = overview(adapter.clone(), &queues, &recorder, &own, input).await;
        let row = all.unwrap().queues.remove(0);
        let stats = adapter.topic_stats(queue).await.unwrap().depth;
        let listed = adapter.list_topics().await.unwrap().remove(0).depth;
        (row.depth, row.running, row.running_since, stats, listed)
    }

    /// Looks until `counted` holds, and says what there is when it never does.
    async fn until(
        adapter: &Arc<SwappableAdapter>,
        queue: &str,
        counted: impl Fn(&Counts) -> bool,
    ) -> Counts {
        for _ in 0..400 {
            let now = counts(adapter, queue).await;
            if counted(&now) {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("{:?}", counts(adapter, queue).await)
    }

    /// While nobody runs its function a job waits, though it was handed out,
    /// and so do the ones behind it. That is so for a person's queue as for
    /// another worker's: nothing here knows whose it is. And so it is with
    /// `run_jobs_in: worker` once the broker is gone: nobody else takes the job.
    #[tokio::test]
    async fn a_job_whose_function_is_not_there_waits_and_does_not_run() {
        use crate::adapters::builtin::BuiltinAdapter;
        use crate::store::{InMemoryStore, Look};

        for (queue, function, kind, hands_back) in [
            ("harness-turn", "harness::turn", "fifo", false),
            ("emails", "mailer::send", "standard", false),
            ("emails", "mailer::send", "standard", true),
        ] {
            let worker = Arc::new(ComingAndGoing {
                hands_back,
                ..ComingAndGoing::default()
            });
            let asked = Asked::default();
            let invoker: Arc<dyn Invoker> = worker.clone();
            let builtin = Arc::new(BuiltinAdapter::new(
                Arc::new(InMemoryStore::new()),
                invoker.clone(),
            ));
            let config = FunctionQueueConfig {
                concurrency: 64,
                r#type: kind.to_string(),
                message_group_field: (kind == "fifo").then(|| "session_id".to_string()),
                ..FunctionQueueConfig::default()
            };
            builtin.setup_function_queue(queue, &config).await.unwrap();
            let receiver = builtin.consume_function_queue(queue, 64).await.unwrap();
            let consumer = tokio::spawn(run_consumer(
                queue.to_string(),
                config,
                builtin.clone(),
                invoker,
                asked.clone(),
                receiver,
            ));
            let send = async |receipt: &str, session: &str| {
                let data = json!({ "session_id": session });
                builtin
                    .publish_to_function_queue(
                        queue, function, data, receipt, 2, 1, None, None, None, None,
                    )
                    .await
                    .unwrap();
            };
            for (i, session) in ["a", "a", "a", "b"].into_iter().enumerate() {
                send(&format!("receipt-{i}"), session).await;
            }
            let adapter = Arc::new(SwappableAdapter::new(builtin.clone(), "builtin"));

            let all_wait = (Some(4), Some(0), None, 4, 4);
            until(&adapter, queue, |now| *now == all_wait).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(counts(&adapter, queue).await, all_wait, "{queue}");
            assert_eq!(asked.missed(queue).0, [function]);
            let line = adapter.waiting(queue, Look::First(3)).await.unwrap();
            assert_eq!((line.waiting, line.jobs.len()), (4, 3));
            let sessions: Vec<_> = line.jobs.iter().map(|job| &job.payload["data"]).collect();
            assert_eq!(sessions[0], &json!({ "session_id": "a" }));

            // Its worker is back: they run at once, since then.
            let back = crate::tries::now_ms();
            worker.is_there(true);
            let now = until(&adapter, queue, |now| now.1 > Some(1)).await;
            assert!(now.2.unwrap() >= back, "{now:?}");
            // The ones of one group go one by one: the others wait for it.
            let (wait, run) = if kind == "fifo" { (2, 2) } else { (0, 4) };
            let now = until(&adapter, queue, |now| now.1 == Some(run)).await;
            assert_eq!((now.0, now.3), (Some(wait), wait));
            assert_eq!(asked.missed(queue), (vec![], None));

            // It goes again: it is missing since then.
            let gone = crate::tries::now_ms();
            worker.is_there(false);
            send("receipt-4", "c").await;
            until(&adapter, queue, |_| asked.missed(queue).1.is_some()).await;
            assert!(asked.missed(queue).1.unwrap() >= gone);
            worker.is_there(true);
            worker.ends.0.add_permits(5);
            until(&adapter, queue, |now| {
                (now.0, now.1, now.2) == (Some(0), Some(0), None)
            })
            .await;
            assert_eq!(builtin.topic_stats(queue).await.unwrap().delivered, 5);
            consumer.abort();
        }
    }

    /// After a restart nobody sends again what the store still has: its
    /// functions are known from its deliveries, also while they are not there.
    #[tokio::test]
    async fn a_delivery_says_which_function_its_queue_runs() {
        for kind in ["fifo", "standard"] {
            let config = FunctionQueueConfig {
                r#type: kind.to_string(),
                message_group_field: (kind == "fifo").then(|| "session_id".to_string()),
                ..FunctionQueueConfig::default()
            };
            let asked = Asked::default();
            let (sender, receiver) = mpsc::channel(1);
            let consumer = tokio::spawn(run_consumer(
                "harness-turn".to_string(),
                config,
                Arc::new(RecordingAdapter::default()),
                Arc::new(ComingAndGoing::default()),
                asked.clone(),
                receiver,
            ));
            sender.send(message(1, "s1", 1, 0)).await.unwrap();
            sender.reserve().await.unwrap();
            tokio::task::yield_now().await;
            let functions: Vec<_> = asked.of("harness-turn").into_iter().collect();
            assert_eq!(functions, ["harness::turn"], "{kind}");
            consumer.abort();
        }
    }

    /// Without the field its queue runs in order by, a message is never
    /// handed to its function: it is tried as often as any, and says why.
    #[tokio::test]
    async fn a_message_without_its_group_gives_up_uncalled_and_says_why() {
        use crate::adapters::builtin::BuiltinAdapter;
        use crate::store::InMemoryStore;

        let invoker = Arc::new(RefusingInvoker::default());
        let builtin = Arc::new(BuiltinAdapter::new(
            Arc::new(InMemoryStore::new()),
            invoker.clone(),
        ));
        let config = FunctionQueueConfig {
            max_retries: 2,
            backoff_ms: 1,
            r#type: "fifo".to_string(),
            message_group_field: Some("to".to_string()),
            ..FunctionQueueConfig::default()
        };
        builtin
            .setup_function_queue("emails", &config)
            .await
            .unwrap();
        let receiver = builtin.consume_function_queue("emails", 4).await.unwrap();
        let consumer = tokio::spawn(run_grouped_fifo(
            "emails".to_string(),
            config,
            FIFO_GROUP_IDLE,
            builtin.clone(),
            invoker.clone(),
            Asked::default(),
            receiver,
        ));
        builtin
            .publish_to_function_queue(
                "emails",
                "mailer::send",
                json!({"subject": "x"}),
                "m1",
                2,
                1,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        for _ in 0..400 {
            if builtin.dlq_count("emails").await.unwrap() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        consumer.abort();
        let dead = builtin.dlq_peek("emails", 0, 9).await.unwrap();
        let tries = dead[0]["tries"].as_array().unwrap();
        assert_eq!(tries.len(), 3);
        assert!(
            tries
                .iter()
                .all(|t| t["error"].as_str().unwrap().contains("'to'")),
            "{tries:?}"
        );
        assert_eq!(invoker.calls.load(Ordering::SeqCst), 0);
        builtin.shutdown().await;
    }

    #[tokio::test]
    async fn a_message_that_gives_up_keeps_why_each_try_failed() {
        give_up("standard").await;
    }

    /// A FIFO queue retries in place: its one settlement carries every try.
    #[tokio::test]
    async fn a_fifo_message_that_gives_up_keeps_why_each_try_failed() {
        give_up("fifo").await;
    }

    #[test]
    fn an_adapter_with_no_function_queues_refuses_one_with_the_redis_text() {
        let inner = Arc::new(RecordingAdapter::default());
        let adapter = Arc::new(crate::adapter::SwappableAdapter::new(inner, "redis"));
        let refused = function_queues(adapter).err().unwrap();
        assert_eq!(
            refused.to_string(),
            "Redis does not support durable function queues"
        );
    }

    #[tokio::test]
    async fn enqueue_holds_the_limit_of_nesting() {
        let adapter = Arc::new(RecordingAdapter::default());
        let mut config = QueueConfig::default();
        config
            .queue_configs
            .insert("emails".to_string(), FunctionQueueConfig::default());
        let runtime = FunctionQueueRuntime::new(
            Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9")),
            Arc::new(SwappableAdapter::new(adapter.clone(), "recording")),
            Arc::new(TimingInvoker::default()),
            Arc::new(tokio::sync::RwLock::new(Arc::new(config))),
            Arc::new(tokio::sync::RwLock::new(())),
        );
        let send = |depth: usize| {
            let data = (0..depth).fold(json!(1), |inner, _| json!([inner]));
            runtime.enqueue(EnqueueInput {
                queue: "emails".to_string(),
                function_id: "mailer::send".to_string(),
                data,
                message_receipt_id: "receipt".to_string(),
                traceparent: None,
                baggage: None,
                namespace: None,
                _caller_worker_id: None,
            })
        };
        send(crate::functions::MAX_DATA_DEPTH).await.unwrap();
        let refused = send(crate::functions::MAX_DATA_DEPTH + 1).await;
        let refused = refused.unwrap_err().to_string();
        assert!(refused.contains("at most 122"), "{refused}");
        assert_eq!(adapter.published.lock().unwrap().len(), 1);
    }
}
