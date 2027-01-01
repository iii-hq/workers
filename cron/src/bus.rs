//! What the saved schedules need of the engine, behind a trait so that the
//! tests can stop any part of it: calls, this worker's own events, and
//! whether there is a connection at all.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use iii_helpers::observability::extract_traceparent;
use iii_helpers::observability::opentelemetry::trace::FutureExt;
use iii_sdk::errors::Error;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{CallAction, CallRequest, CallRequestWithMetadata, IIIClient};
use serde_json::Value;

pub use crate::chats::ChatChanges;

/// A boxed answer: the trait is used as an object.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One call to make.
#[derive(Debug, Clone)]
pub struct Outgoing {
    pub function_id: String,
    pub namespace: Option<String>,
    pub payload: Value,
    pub timeout: Duration,
    /// The id of the trace the call starts: 32 hexadecimal digits.
    pub trace_id: Option<String>,
}

impl Outgoing {
    pub fn new(function_id: impl Into<String>, payload: Value, timeout: Duration) -> Self {
        Self {
            function_id: function_id.into(),
            namespace: None,
            payload,
            timeout,
            trace_id: None,
        }
    }

    pub fn in_namespace(mut self, namespace: Option<String>) -> Self {
        self.namespace = namespace;
        self
    }

    pub fn traced(mut self, trace_id: &str) -> Self {
        self.trace_id = Some(trace_id.to_string());
        self
    }
}

pub trait Bus: Send + Sync + 'static {
    /// The namespace a call goes to when it names none.
    fn namespace(&self) -> String {
        "default".into()
    }

    /// Calls a function and waits for its answer.
    fn call(&self, call: Outgoing) -> Answer<'_, Result<Value, Error>>;

    /// Tells the observers of one of this worker's events.
    fn emit(&self, function_id: &'static str, event: Value);

    /// Whether the engine is there. The answers of the calls in progress are
    /// lost when it goes.
    fn connected(&self) -> bool;

    fn chat_changes(&self) -> &ChatChanges;
}

/// The engine this worker is connected to.
pub struct EngineBus {
    iii: Arc<IIIClient>,
    changes: ChatChanges,
}

impl EngineBus {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self {
            iii,
            changes: ChatChanges::default(),
        }
    }
}

/// The W3C header of a new trace with `trace_id`. The span it names is the
/// trace's root, and its first half tells it from any other.
fn traceparent(trace_id: &str) -> String {
    let span = trace_id.get(..16).unwrap_or("0000000000000001");
    format!("00-{trace_id}-{span}-01")
}

impl Bus for EngineBus {
    fn namespace(&self) -> String {
        self.iii.namespace().unwrap_or_else(|| "default".into())
    }

    fn call(&self, call: Outgoing) -> Answer<'_, Result<Value, Error>> {
        Box::pin(async move {
            // The SDK would hold the call until there is a connection, and
            // make it then, whoever asked having given up or not.
            if !self.connected() {
                return Err(Error::NotConnected);
            }
            let mut request = CallRequestWithMetadata::from(CallRequest {
                timeout_ms: Some(u64::try_from(call.timeout.as_millis()).unwrap_or(u64::MAX)),
                ..CallRequest::new(call.function_id, call.payload)
            });
            if let Some(namespace) = call.namespace {
                request = request.namespace(namespace);
            }
            let answer = self.iii.call(request);
            match call.trace_id {
                Some(trace_id) => {
                    let context = extract_traceparent(&traceparent(&trace_id));
                    answer.with_context(context).await
                }
                None => answer.await,
            }
        })
    }

    fn emit(&self, function_id: &'static str, event: Value) {
        // As for a tick: an event while the connection is down would wait in
        // the SDK and arrive late with every other one.
        if !self.iii.is_observed(function_id) || !self.connected() {
            return;
        }
        let iii = self.iii.clone();
        tokio::spawn(async move {
            let request = CallRequest {
                action: Some(CallAction::Void),
                ..CallRequest::new(function_id, event)
            };
            if let Err(error) = iii.call(request).await {
                tracing::warn!(%function_id, %error, "event not sent");
            }
        });
    }

    fn chat_changes(&self) -> &ChatChanges {
        &self.changes
    }

    fn connected(&self) -> bool {
        self.iii.get_connection_state() == IIIConnectionState::Connected
    }
}
