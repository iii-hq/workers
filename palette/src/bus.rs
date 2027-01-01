//! What this worker needs of the engine, behind a trait so that the tests can
//! stop any part of it.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::Value;

/// A boxed answer: the trait is used as an object.
pub type Answer<'a> = Pin<Box<dyn Future<Output = Result<Value, Error>> + Send + 'a>>;

pub trait Bus: Send + Sync + 'static {
    /// Calls a function and waits for its answer.
    fn call(&self, function_id: &'static str, payload: Value, timeout: Duration) -> Answer<'_>;
}

/// The engine this worker is connected to.
pub struct EngineBus(pub Arc<IIIClient>);

impl Bus for EngineBus {
    fn call(&self, function_id: &'static str, payload: Value, timeout: Duration) -> Answer<'_> {
        Box::pin(async move {
            // The SDK would hold the call until there is a connection.
            if self.0.get_connection_state() != IIIConnectionState::Connected {
                return Err(Error::NotConnected);
            }
            let request = CallRequest {
                timeout_ms: Some(u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX)),
                ..CallRequest::new(function_id, payload)
            };
            self.0.call(request).await
        })
    }
}

/// Nobody on this engine has the function: there is nothing to wait for.
pub fn absent(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. } if code == "function_not_found")
}
