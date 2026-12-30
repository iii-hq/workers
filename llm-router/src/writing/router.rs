//! The calls to the router's own functions and the engine, behind a seam so
//! tests run without either.
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::chat::abort::make_abort;
use crate::chat::chat::{ChatCall, ChatPipeline};
use crate::chat::complete::make_complete;
use crate::small;
use crate::surface;
use crate::types::errors::{RouterCode, RouterError, invalid_request_from_serde};
use crate::types::router::CompleteResponse;

pub const MODELS_ID: &str = surface::MODELS_LIST_ID;
pub const PROVIDERS_ID: &str = surface::PROVIDER_LIST_ID;
pub const COMPLETE_ID: &str = surface::COMPLETE_ID;
pub const ABORT_ID: &str = surface::ABORT_ID;
pub const FUNCTIONS_ID: &str = "engine::functions::list";

pub trait Router: Send + Sync {
    fn call(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> impl Future<Output = Result<Value, Error>> + Send;
}

type Complete =
    Box<dyn Fn(ChatCall) -> BoxFuture<'static, Result<CompleteResponse, Error>> + Send + Sync>;

/// The router's own functions without a way over the engine, which is asked
/// for its own only.
pub struct InProcess {
    pipeline: Arc<ChatPipeline>,
    complete: Complete,
}

impl InProcess {
    pub fn new(pipeline: Arc<ChatPipeline>) -> Self {
        let complete = Box::new(make_complete(pipeline.iii.clone(), pipeline.clone()));
        Self { pipeline, complete }
    }

    async fn answer(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        Ok(match function_id {
            PROVIDERS_ID => json!(small::providers(&self.pipeline).await?),
            MODELS_ID => json!(small::models(&self.pipeline).await),
            COMPLETE_ID => {
                let call = serde_json::from_value(payload).map_err(invalid_request_from_serde)?;
                // Here nothing was started. Only the time-out of `Router::call`
                // means that a model may still write.
                let answer = (self.complete)(call).await.map_err(|error| match error {
                    Error::Timeout => {
                        let why = "The response stream could not be started. Try again.";
                        RouterError::new(RouterCode::StreamSetupFailed, why).into()
                    }
                    other => other,
                });
                json!(answer?)
            }
            ABORT_ID => {
                let call = serde_json::from_value(payload).map_err(invalid_request_from_serde)?;
                json!(make_abort(self.pipeline.inflight.clone())(call).await?)
            }
            other => return Err(Error::Handler(format!("{other} is not the router's"))),
        })
    }
}

impl Router for InProcess {
    async fn call(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, Error> {
        if function_id == FUNCTIONS_ID {
            return Router::call(&self.pipeline.iii, function_id, payload, timeout_ms).await;
        }
        // A completion goes on in a task of its own after this, as it does for
        // a caller over the engine: who gives up on it has to abort it.
        tokio::time::timeout(
            Duration::from_millis(timeout_ms),
            self.answer(function_id, payload),
        )
        .await
        .unwrap_or(Err(Error::Timeout))
    }
}

/// For a caller outside the router.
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

#[cfg(test)]
#[path = "router_tests.rs"]
mod tests;
