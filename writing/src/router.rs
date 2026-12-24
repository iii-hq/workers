//! The calls to `llm-router` and the engine, behind a seam so tests run
//! without either.
use std::future::Future;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::Value;

pub const MODELS_ID: &str = "router::models::list";
pub const PROVIDERS_ID: &str = "router::provider::list";
pub const COMPLETE_ID: &str = "router::complete";
pub const ABORT_ID: &str = "router::abort";
pub const FUNCTIONS_ID: &str = "engine::functions::list";

pub trait Router: Send + Sync {
    fn call(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> impl Future<Output = Result<Value, Error>> + Send;
}

impl Router for IIIClient {
    async fn call(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, Error> {
        IIIClient::call(
            self,
            CallRequest {
                timeout_ms: Some(timeout_ms),
                ..CallRequest::new(function_id, payload)
            },
        )
        .await
    }
}

/// An error's code, without a message that could repeat the text.
pub fn reason(error: &Error) -> String {
    match error {
        Error::Remote { code, .. } => code.clone(),
        Error::Timeout => "timeout".into(),
        _ => "the call failed".into(),
    }
}
