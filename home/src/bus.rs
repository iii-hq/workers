//! What this worker needs of the engine, behind a trait so that the tests can
//! stop any part of it: calls, and its own events.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{CallAction, CallRequest, CallRequestWithMetadata, IIIClient};
use serde_json::Value;
use tokio::sync::mpsc;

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
    /// Waits for the engine when it is away. The others are of the moment,
    /// and are dropped.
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
    events: mpsc::UnboundedSender<Event>,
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

/// Sends the events one by one, so they arrive in the order of the changes.
async fn tell(iii: Arc<IIIClient>, mut queue: mpsc::UnboundedReceiver<Event>) {
    while let Some(event) = queue.recv().await {
        while event.waits && !connected(&iii) {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        if !connected(&iii) {
            continue;
        }
        let request = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(event.function_id, event.event)
        };
        if let Err(error) = iii.call(request).await {
            tracing::warn!(function_id = event.function_id, %error, "event not sent");
        }
    }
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
        // Fails only when the worker is stopping.
        let _ = self.events.send(event);
    }
}
