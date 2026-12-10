//! The engine connection. The TUI is one iii worker: calls go through
//! [`IIIClient::call`], and live events reach it through observers whose
//! targets are functions this process registers. Each target forwards the
//! observed call's input into the app's event channel.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use iii_sdk::runtime::{FunctionRef, IIIConnectionState, WorkerMetadata};
use iii_sdk::{
    CallRequest, Capture, IIIClient, InitOptions, ObserverHandle, RegisterFunction, Source,
    WorkerIdentityMode, register_worker,
};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::event::{AppEvent, Topic};

/// Ordinary reads and writes.
pub const CALL_TIMEOUT_MS: u64 = 30_000;
/// Compaction summarises the whole history with a model.
pub const SLOW_CALL_TIMEOUT_MS: u64 = 300_000;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

struct Inner {
    client: IIIClient,
    /// Keeps the handler ids of two TUIs on one engine apart.
    instance: String,
    next_handler: AtomicU64,
    tx: UnboundedSender<AppEvent>,
}

/// One live observer and the local function it targets. Dropping it leaves
/// both registered until the process exits; [`Subscription::dispose`]
/// removes them.
pub struct Subscription {
    function: FunctionRef,
    observer: ObserverHandle,
}

impl Subscription {
    pub async fn dispose(self) {
        // Best effort: the engine also drops both when this worker leaves.
        let _ = self.observer.dispose().await;
        self.function.unregister();
    }
}

/// Names this client apart from every other one on the same engine. A
/// process id is only unique on one host and in one pid namespace, so two
/// clients could share it and collide on the worker name and handler ids.
fn new_instance() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Engine {
    pub async fn connect(url: &str, tx: UnboundedSender<AppEvent>) -> Result<Self> {
        let instance = new_instance();
        let client = register_worker(
            url,
            InitOptions {
                metadata: Some(WorkerMetadata {
                    name: format!("harness-tui-{instance}"),
                    description: Some("Terminal UI for the iii agent harness".to_string()),
                    ..Default::default()
                }),
                identity: WorkerIdentityMode::Explicit,
                ..Default::default()
            },
        );
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        while client.get_connection_state() != IIIConnectionState::Connected {
            if Instant::now() >= deadline {
                client.shutdown();
                bail!("could not reach the iii engine at {url} (pass --engine-url or set III_URL)");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(Self {
            inner: Arc::new(Inner {
                client,
                instance,
                next_handler: AtomicU64::new(0),
                tx,
            }),
        })
    }

    /// A connection that never connects: a test builds an app on it and
    /// answers the calls it makes itself.
    #[cfg(test)]
    pub fn offline(tx: UnboundedSender<AppEvent>) -> Self {
        Self {
            inner: Arc::new(Inner {
                client: IIIClient::new("ws://127.0.0.1:0"),
                instance: "test".to_string(),
                next_handler: AtomicU64::new(0),
                tx,
            }),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.inner.client.get_connection_state() == IIIConnectionState::Connected
    }

    pub async fn call(&self, function_id: &str, payload: Value) -> Result<Value> {
        self.call_with_timeout(function_id, payload, CALL_TIMEOUT_MS)
            .await
    }

    pub async fn call_with_timeout(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value> {
        self.inner
            .client
            .call(CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(timeout_ms),
            })
            .await
            .with_context(|| format!("{function_id} failed"))
    }

    /// Observe `function_id` and forward each matching call's input to the
    /// app as `AppEvent::Engine(topic, input)`. The handler id carries the
    /// `iii::` prefix, like the console's, so deliveries stay out of the
    /// trace list.
    pub fn subscribe(
        &self,
        topic: Topic,
        function_id: &str,
        filters: Option<Value>,
    ) -> Subscription {
        let n = self.inner.next_handler.fetch_add(1, Ordering::Relaxed);
        let target = format!("iii::harness-tui::{}::{n}", self.inner.instance);
        let tx = self.inner.tx.clone();
        let function = self.inner.client.register_function(
            target.as_str(),
            RegisterFunction::new_async(move |envelope: Value| {
                let tx = tx.clone();
                async move {
                    if let Some(input) = envelope.get("input") {
                        let _ = tx.send(AppEvent::Engine(topic, input.clone()));
                    }
                    Ok(json!({ "ok": true }))
                }
            }),
        );
        let mut source = Source::function(function_id).capture([Capture::Input]);
        if let Some(filters) = filters {
            source = source.filters(filters);
        }
        let observer = self.inner.client.observe(source, target.as_str());
        Subscription { function, observer }
    }

    pub fn shutdown(&self) {
        self.inner.client.shutdown();
    }
}

/// One function call on the engine. Code that only calls functions takes
/// this, so a test can answer in the engine's place.
pub trait Call: Send + Sync + 'static {
    fn call(&self, function_id: &str, payload: Value)
    -> impl Future<Output = Result<Value>> + Send;
}

impl Call for Engine {
    fn call(
        &self,
        function_id: &str,
        payload: Value,
    ) -> impl Future<Output = Result<Value>> + Send {
        Engine::call(self, function_id, payload)
    }
}

/// Filter an observer to one session's calls.
pub fn session_filter(session_id: &str) -> Value {
    json!({ "input.session_id": { "$eq": session_id } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_clients_never_share_an_instance_name() {
        assert_ne!(new_instance(), new_instance());
    }

    #[test]
    fn instance_name_is_a_uuid_not_a_process_id() {
        let instance = new_instance();
        assert_ne!(instance, std::process::id().to_string());
        assert!(uuid::Uuid::parse_str(&instance).is_ok());
    }
}
