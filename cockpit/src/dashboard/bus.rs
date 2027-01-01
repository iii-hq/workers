//! What this worker needs of the engine, behind a trait so that the tests can
//! stop any part of it: calls, and its own events.

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use iii_renamed_functions::other_name;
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
    pub timeout: Duration,
}

impl Outgoing {
    pub fn new(function_id: impl Into<String>, payload: Value, timeout: Duration) -> Self {
        Self {
            function_id: function_id.into(),
            payload,
            metadata: None,
            timeout,
        }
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
    before: Arc<RwLock<BTreeSet<String>>>,
}

impl EngineBus {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        let (events, queue) = mpsc::unbounded_channel();
        let before = Arc::default();
        tokio::spawn(tell(iii.clone(), queue, Arc::clone(&before)));
        Self {
            iii,
            events,
            before,
        }
    }

    /// The ids of before that are this worker's now. An event is told under its
    /// own as well: the apps of before observe it. Another worker that has it
    /// tells its own.
    pub fn tells_before(&self, ids: BTreeSet<String>) {
        *self.before.write().unwrap_or_else(PoisonError::into_inner) = ids;
    }
}

fn connected(iii: &IIIClient) -> bool {
    iii.get_connection_state() == IIIConnectionState::Connected
}

/// Sends the events one by one, each once the one before is out, so they arrive
/// in the order of the changes: a void call of a function of this same worker
/// runs beside the next one. No observer is waited for, as the answer is this
/// worker's own.
async fn tell(
    iii: Arc<IIIClient>,
    mut queue: mpsc::UnboundedReceiver<(Instant, Event)>,
    before: Arc<RwLock<BTreeSet<String>>>,
) {
    // When the engine was found away last. No absence goes unseen while events
    // wait: the SDK connects again after 2 seconds at the earliest, and no
    // delivery takes longer.
    let mut away = None;
    while let Some((said, event)) = queue.recv().await {
        let before = other_name(event.function_id).filter(|id| {
            let before = before.read().unwrap_or_else(PoisonError::into_inner);
            before.contains(id)
        });
        for function_id in [Some(event.function_id), before.as_deref()]
            .into_iter()
            .flatten()
        {
            loop {
                if !connected(&iii) {
                    away = Some(Instant::now());
                }
                if !event.waits && (said.elapsed() > MOMENT || away > Some(said)) {
                    break;
                }
                let Err(error) = deliver(&iii, function_id, &event.event).await else {
                    break;
                };
                if !event.waits || !matches!(error, Error::NotConnected) {
                    tracing::warn!(function_id, %error, "event not sent");
                    break;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
    }
}

async fn deliver(iii: &IIIClient, function_id: &str, event: &Value) -> Result<(), Error> {
    if !connected(iii) {
        return Err(Error::NotConnected);
    }
    let request = CallRequest {
        timeout_ms: Some(u64::try_from(DELIVERY.as_millis()).unwrap_or(u64::MAX)),
        ..CallRequest::new(function_id, event.clone())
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
