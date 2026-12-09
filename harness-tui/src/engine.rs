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
    backend: Backend,
}

#[derive(Clone)]
enum Backend {
    Live(Arc<Inner>),
    Demo(Arc<crate::demo::Examples>),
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
pub struct Subscription(Option<(FunctionRef, ObserverHandle)>);

impl Subscription {
    pub async fn dispose(self) {
        // Best effort: the engine also drops both when this worker leaves.
        if let Some((function, observer)) = self.0 {
            let _ = observer.dispose().await;
            function.unregister();
        }
    }
}

impl Engine {
    pub async fn connect(url: &str, tx: UnboundedSender<AppEvent>) -> Result<Self> {
        let instance = std::process::id().to_string();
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
            backend: Backend::Live(Arc::new(Inner {
                client,
                instance,
                next_handler: AtomicU64::new(0),
                tx,
            })),
        })
    }

    /// A connection that never connects: a test builds an app on it and
    /// answers the calls it makes itself.
    #[cfg(test)]
    pub fn offline(tx: UnboundedSender<AppEvent>) -> Self {
        Self {
            backend: Backend::Live(Arc::new(Inner {
                client: IIIClient::new("ws://127.0.0.1:0"),
                instance: "test".to_string(),
                next_handler: AtomicU64::new(0),
                tx,
            })),
        }
    }

    pub fn demo(examples: Arc<crate::demo::Examples>) -> Self {
        Self {
            backend: Backend::Demo(examples),
        }
    }

    pub fn is_connected(&self) -> bool {
        match &self.backend {
            Backend::Demo(_) => true,
            Backend::Live(inner) => {
                inner.client.get_connection_state() == IIIConnectionState::Connected
            }
        }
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
        let inner = match &self.backend {
            Backend::Demo(examples) => return examples.call(function_id, payload),
            Backend::Live(inner) => inner,
        };
        inner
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
        let Backend::Live(inner) = &self.backend else {
            return Subscription(None);
        };
        let n = inner.next_handler.fetch_add(1, Ordering::Relaxed);
        let target = format!("iii::harness-tui::{}::{n}", inner.instance);
        let tx = inner.tx.clone();
        let function = inner.client.register_function(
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
        let observer = inner.client.observe(source, target.as_str());
        Subscription(Some((function, observer)))
    }

    pub fn shutdown(&self) {
        if let Backend::Live(inner) = &self.backend {
            inner.client.shutdown();
        }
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
