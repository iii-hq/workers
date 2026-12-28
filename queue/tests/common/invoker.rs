#![allow(dead_code)]
//! An invoker for adapter-direct e2e tests: each subscriber id names the
//! function its messages go to, called through the engine. The adapters are
//! driven without `queue::on-message` in between, so a test exercises the
//! transport alone.

use std::sync::Arc;

use async_trait::async_trait;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::Value;

use super::test_invoker::{TestInvoker, test_invoker};

pub struct FunctionInvoker {
    iii: Arc<IIIClient>,
}

impl FunctionInvoker {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self { iii }
    }
}

#[async_trait]
impl TestInvoker for FunctionInvoker {
    /// The `deliver` of a test invoker calls this with the subscriber id.
    async fn call(&self, function_id: &str, payload: Value) -> Result<Option<Value>, String> {
        self.iii
            .call(CallRequest::new(function_id, payload))
            .await
            .map(Some)
            .map_err(|error| error.to_string())
    }
}
test_invoker!(FunctionInvoker);
