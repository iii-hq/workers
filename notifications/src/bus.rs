//! What this worker needs of the engine, behind a trait so that the tests can
//! stop any part of it: calls, and its own events.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{CallRequest, CallRequestWithMetadata, IIIClient};
use serde_json::Value;
use tokio::sync::mpsc;

/// An event that is not delivered by then is left, so that those after it are
/// not held.
const DELIVERY: Duration = Duration::from_secs(2);
/// One of the moment that is not out by then is of a moment gone by.
const MOMENT: Duration = Duration::from_secs(3);

/// A boxed answer: the trait is used as an object.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One call to make.
#[derive(Debug, Clone)]
pub struct Outgoing {
    pub function_id: String,
    pub payload: Value,
    pub metadata: Option<Value>,
    /// Without one it is this worker's.
    pub namespace: Option<String>,
    pub timeout: Duration,
}

impl Outgoing {
    pub fn new(function_id: impl Into<String>, payload: Value, timeout: Duration) -> Self {
        Self {
            function_id: function_id.into(),
            payload,
            metadata: None,
            namespace: None,
            timeout,
        }
    }

    /// Of a function that is looked for there and nowhere else.
    pub fn in_namespace(mut self, namespace: String) -> Self {
        self.namespace = Some(namespace);
        self
    }

    pub fn with_metadata(mut self, metadata: Option<Value>) -> Self {
        self.metadata = metadata;
        self
    }
}

/// One of this worker's events, on its way out.
#[derive(Debug, Clone)]
pub struct Event {
    pub function_id: &'static str,
    pub event: Value,
    /// Waits for the engine when it is away. The others are of the moment, and
    /// are dropped, also when it went and came back before their turn.
    pub waits: bool,
}

pub trait Bus: Send + Sync + 'static {
    /// Calls a function and waits for its answer.
    fn call(&self, call: Outgoing) -> Answer<'_, Result<Value, Error>>;

    /// Tells the observers of one of this worker's events, after those told
    /// before it.
    fn emit(&self, event: Event);
}

/// The engine this worker is connected to.
pub struct EngineBus {
    iii: Arc<IIIClient>,
    events: mpsc::UnboundedSender<(Instant, Event)>,
}

impl EngineBus {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        let (events, queue) = mpsc::unbounded_channel();
        tokio::spawn(tell(iii.clone(), queue));
        Self { iii, events }
    }
}

fn connected(iii: &IIIClient) -> bool {
    iii.get_connection_state() == IIIConnectionState::Connected
}

/// Sends the events one by one, each once the one before is out, so they arrive
/// in the order of the changes: a void call of a function of this same worker
/// runs beside the next one. No observer is waited for, as the answer is this
/// worker's own.
async fn tell(iii: Arc<IIIClient>, mut queue: mpsc::UnboundedReceiver<(Instant, Event)>) {
    // When the engine was found away last. No absence goes unseen while events
    // wait: the SDK connects again after 2 seconds at the earliest, and no
    // delivery takes longer.
    let mut away = None;
    while let Some((said, event)) = queue.recv().await {
        loop {
            if !connected(&iii) {
                away = Some(Instant::now());
            }
            if !event.waits && (said.elapsed() > MOMENT || away > Some(said)) {
                break;
            }
            let Err(error) = deliver(&iii, &event).await else {
                break;
            };
            if !event.waits || !matches!(error, Error::NotConnected) {
                tracing::warn!(function_id = event.function_id, %error, "event not sent");
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

async fn deliver(iii: &IIIClient, event: &Event) -> Result<(), Error> {
    if !connected(iii) {
        return Err(Error::NotConnected);
    }
    let request = CallRequest {
        timeout_ms: Some(u64::try_from(DELIVERY.as_millis()).unwrap_or(u64::MAX)),
        ..CallRequest::new(event.function_id, event.event.clone())
    };
    iii.call(request).await.map(|_| ())
}

impl Bus for EngineBus {
    fn call(&self, call: Outgoing) -> Answer<'_, Result<Value, Error>> {
        Box::pin(async move {
            // The SDK would hold the call until there is a connection, and
            // make it then, whoever asked having given up or not.
            if !connected(&self.iii) {
                return Err(Error::NotConnected);
            }
            let mut request = CallRequestWithMetadata::from(CallRequest {
                timeout_ms: Some(u64::try_from(call.timeout.as_millis()).unwrap_or(u64::MAX)),
                ..CallRequest::new(call.function_id, call.payload)
            });
            if let Some(metadata) = call.metadata {
                request = request.metadata(metadata);
            }
            if let Some(namespace) = call.namespace {
                request = request.namespace(namespace);
            }
            self.iii.call(request).await
        })
    }

    fn emit(&self, event: Event) {
        if event.waits || connected(&self.iii) {
            // Fails only when the worker is stopping.
            let _ = self.events.send((Instant::now(), event));
        }
    }
}
