//! What this worker asks of others, behind a trait so that the tests can stop
//! any part of it.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::Value;

const TIMEOUT: Duration = Duration::from_secs(10);

pub type Answer<'a> = Pin<Box<dyn Future<Output = Result<Value, Error>> + Send + 'a>>;

pub trait Engine: Send + Sync + 'static {
    fn call(&self, function_id: &str, payload: Value) -> Answer<'_>;
}

/// The engine this worker is connected to.
pub struct Live(pub Arc<IIIClient>);

impl Engine for Live {
    fn call(&self, function_id: &str, payload: Value) -> Answer<'_> {
        let request = CallRequest {
            timeout_ms: Some(TIMEOUT.as_millis() as u64),
            ..CallRequest::new(function_id, payload)
        };
        Box::pin(async move {
            // The SDK would hold the call until there is a connection.
            if !matches!(self.0.get_connection_state(), IIIConnectionState::Connected) {
                return Err(Error::NotConnected);
            }
            self.0.call(request).await
        })
    }
}
