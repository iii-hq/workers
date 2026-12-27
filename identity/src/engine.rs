//! What this worker asks the engine.
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use iii_sdk::{CallRequest, IIIClient};
use serde_json::json;
use uuid::Uuid;

pub type Asked<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// The engine in production, a stand-in in tests.
pub trait Engine: Send + Sync {
    /// Whether a connection with this id is open. `engine::workers::list`
    /// would not do: it leaves out connections that told no process id.
    fn is_connected(&self, id: Uuid) -> Asked<'_, bool>;

    /// The connections the engine lists.
    fn listed(&self) -> Asked<'_, Vec<Uuid>>;
}

impl Engine for Arc<IIIClient> {
    fn is_connected(&self, id: Uuid) -> Asked<'_, bool> {
        Box::pin(async move {
            let answer = self
                .call(CallRequest {
                    timeout_ms: Some(5_000),
                    ..CallRequest::new(
                        "engine::workers::is-connected",
                        json!({ "worker_id": id.to_string() }),
                    )
                })
                .await
                .map_err(|error| error.to_string())?;
            answer["connected"]
                .as_bool()
                .ok_or_else(|| "engine::workers::is-connected gave no answer".to_owned())
        })
    }

    fn listed(&self) -> Asked<'_, Vec<Uuid>> {
        Box::pin(async move {
            let answer = self
                .call(CallRequest {
                    timeout_ms: Some(5_000),
                    ..CallRequest::new("engine::workers::list", json!({}))
                })
                .await
                .map_err(|error| error.to_string())?;
            let workers = answer["workers"].as_array().ok_or("no list")?;
            // The engine's own workers have a name for an id.
            Ok(workers
                .iter()
                .filter_map(|worker| Uuid::parse_str(worker["id"].as_str()?).ok())
                .collect())
        })
    }
}
