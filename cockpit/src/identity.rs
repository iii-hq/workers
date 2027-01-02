//! What this worker says of itself to the engine: as it connects, and once more
//! when its functions came after that.

use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, TelemetryOptions};
use serde_json::json;

/// The name its container has unless somebody gives it another.
pub const NAME: &str = "cockpit";

const TIMEOUT: Duration = Duration::from_secs(5);

/// What the engine calls this worker. Who starts it may have named it, as
/// Compose does after its container, and the SDK goes by that.
pub fn name() -> String {
    std::env::var("III_WORKER_NAME")
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| NAME.to_string())
}

pub fn metadata() -> WorkerMetadata {
    WorkerMetadata {
        runtime: "rust".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        name: name(),
        os: std::env::consts::OS.to_string(),
        pid: Some(std::process::id()),
        // What the SDK fills in: a registration replaces the one before.
        telemetry: Some(TelemetryOptions {
            framework: Some("iii-rust".to_string()),
            ..TelemetryOptions::default()
        }),
        ..WorkerMetadata::default()
    }
}

/// Registers the worker again, on the connection it has, for the engine to call
/// `engine::on-workers-changed`. That is when the iii app looks for what there
/// is, and nothing tells it of a function that comes later than its worker.
/// Calls under way, functions and observers stay as they are.
pub async fn again(iii: &IIIClient, mut metadata: WorkerMetadata) -> Result<(), Error> {
    // The engine ends a connection that names another one.
    metadata.namespace = iii.namespace();
    iii.call(CallRequest {
        timeout_ms: u64::try_from(TIMEOUT.as_millis()).ok(),
        ..CallRequest::new("engine::workers::register", json!(metadata))
    })
    .await
    .map(|_| ())
}
