//! An [`Invoker`](iii_queue::subscribers::Invoker) for tests, of a type that
//! says only what its test is about. The unit tests of the crate use this file
//! too.

use async_trait::async_trait;
use iii_queue::subscribers::{EngineChanges, EngineEvents};
use serde_json::Value;

/// Each call, and what a test needs to say of the engine. Without that, every
/// function is always there and the engine never restarts.
#[async_trait]
pub trait TestInvoker: Send + Sync + 'static {
    /// A job's function, or the id of the subscriber that gets a message.
    async fn call(&self, function_id: &str, payload: Value) -> Result<Option<Value>, String>;

    async fn call_with_timeout(
        &self,
        function_id: &str,
        payload: Value,
        _timeout_ms: u64,
        _namespace: &str,
    ) -> Result<Option<Value>, String> {
        self.call(function_id, payload).await
    }

    async fn deliver(&self, subscriber: &str, payload: Value) -> Result<Option<Value>, String> {
        self.call(subscriber, payload).await
    }

    async fn function_available(
        &self,
        _function_id: &str,
        _namespace: &str,
    ) -> Result<bool, String> {
        Ok(true)
    }

    fn engine_changes(&self) -> EngineChanges {
        EngineEvents::default().subscribe()
    }

    fn hands_back_unavailable(&self) -> bool {
        false
    }

    async fn connection_epoch(&self) -> Result<Option<u64>, String> {
        Ok(None)
    }

    async fn connection_lost_since(&self, _baseline: u64, _changes: EngineChanges) {
        std::future::pending().await
    }
}

/// Makes the type, a [`TestInvoker`], an `Invoker`.
macro_rules! test_invoker {
    ($invoker:ty) => {
        #[async_trait::async_trait]
        impl iii_queue::subscribers::Invoker for $invoker {
            async fn call_with_timeout(
                &self,
                function_id: &str,
                payload: serde_json::Value,
                timeout_ms: u64,
                namespace: &str,
            ) -> Result<Option<serde_json::Value>, String> {
                TestInvoker::call_with_timeout(self, function_id, payload, timeout_ms, namespace)
                    .await
            }

            async fn deliver(
                &self,
                subscriber: &str,
                payload: serde_json::Value,
            ) -> Result<Option<serde_json::Value>, String> {
                TestInvoker::deliver(self, subscriber, payload).await
            }

            async fn function_available(
                &self,
                function_id: &str,
                namespace: &str,
            ) -> Result<bool, String> {
                TestInvoker::function_available(self, function_id, namespace).await
            }

            fn engine_changes(&self) -> iii_queue::subscribers::EngineChanges {
                TestInvoker::engine_changes(self)
            }

            fn hands_back_unavailable(&self) -> bool {
                TestInvoker::hands_back_unavailable(self)
            }

            async fn connection_epoch(&self) -> Result<Option<u64>, String> {
                TestInvoker::connection_epoch(self).await
            }

            async fn connection_lost_since(
                &self,
                baseline: u64,
                changes: iii_queue::subscribers::EngineChanges,
            ) {
                TestInvoker::connection_lost_since(self, baseline, changes).await
            }
        }
    };
}
pub(crate) use test_invoker;
