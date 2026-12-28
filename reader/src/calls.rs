//! How the reader calls other workers: through the engine, or through stand-ins in tests.
use std::time::Duration;

use futures_util::future::BoxFuture;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{CallRequest, Error, IIIClient};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::failure::Failure;

/// The engine's namespace for workers that declare none.
const DEFAULT_NAMESPACE: &str = "default";

/// How often a waiting call looks whether the connection still stands.
const LOOK_EVERY: Duration = Duration::from_millis(250);

pub trait Caller: Send + Sync {
    fn call<'a>(
        &'a self,
        function: &'static str,
        payload: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Value, Error>>;

    /// This worker's namespace, where its calls look for their function.
    fn namespace(&self) -> String {
        DEFAULT_NAMESPACE.to_owned()
    }
}

impl Caller for IIIClient {
    fn call<'a>(
        &'a self,
        function: &'static str,
        payload: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Value, Error>> {
        let request = CallRequest {
            timeout_ms: Some(timeout_ms),
            ..CallRequest::new(function, payload)
        };
        Box::pin(async move {
            tokio::select! {
                answer = IIIClient::call(self, request) => answer,
                () = cut_off(self) => Err(Error::NotConnected),
            }
        })
    }

    fn namespace(&self) -> String {
        IIIClient::namespace(self)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_NAMESPACE.to_owned())
    }
}

/// Ends when the engine is gone. The SDK lets a call that was under way then wait for its whole time, and everybody
/// who joins that read would wait with it.
async fn cut_off(iii: &IIIClient) {
    loop {
        tokio::time::sleep(LOOK_EVERY).await;
        if iii.get_connection_state() != IIIConnectionState::Connected {
            return;
        }
    }
}

/// Calls `function` and reads its answer as `T`. Neither the error's text nor the answer gets into a failure.
pub async fn ask<T: DeserializeOwned>(
    workers: &dyn Caller,
    function: &'static str,
    payload: Value,
    timeout_ms: u64,
) -> Result<T, Failure> {
    let worker = worker_of(function);
    let answer = workers
        .call(function, payload, timeout_ms)
        .await
        .map_err(|error| Failure::of_call(worker, &error))?;
    serde_json::from_value(answer).map_err(|_| Failure::odd_answer(worker))
}

pub fn worker_of(function: &'static str) -> &'static str {
    function
        .split_once("::")
        .map_or(function, |(worker, _)| worker)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn r16_a_call_ends_when_the_engine_is_gone() {
        let iii = IIIClient::new("ws://127.0.0.1:1");
        let call = Caller::call(&iii, "pdf::to-markdown", json!({}), 60_000);
        let answer = tokio::time::timeout(Duration::from_secs(10), call)
            .await
            .expect("long before the call's own time is up");
        assert!(answer.is_err());
    }
}
