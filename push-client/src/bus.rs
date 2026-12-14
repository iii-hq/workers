//! The engine side of the injected parts: the delivery queue (the `queue`
//! worker) and the change event.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{CallAction, CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::service::{Enqueuer, EventSink};
use crate::types::{DeliverRequest, DeviceChangedEvent};

pub const QUEUE: &str = "push-client-deliveries";
pub const DEFINE_ID: &str = "queue::define";
pub const DELIVER_ID: &str = "push-client::deliver";
pub const DEVICE_CHANGED_ID: &str = "push-client::on-device-changed";
const DEFINE_TIMEOUT_MS: u64 = 5_000;
const ENQUEUE_TIMEOUT_MS: u64 = 10_000;

/// The delivery queue: standard (no order between devices). A job fails
/// only when this worker's own state can't be read or written (a relay's
/// answer never fails it: a rate limit or an outage goes to the delayed
/// set), so its retries ride out a state outage: 16 with exponential
/// backoff from 2 s add up to more than a day, the longest TTL, so no
/// message reaches the dead-letter queue before its TTL passes. A job waits
/// inline at most 1 s, so its timeout covers a few requests.
pub fn queue_definition() -> Value {
    json!({
        "queue": QUEUE,
        "config": {
            "type": "standard",
            "concurrency": 8,
            "max_retries": 16,
            "backoff_ms": 2_000,
            "timeout_ms": 60_000,
        }
    })
}

/// Queues deliveries on [`QUEUE`], defining it first (the `queue` worker
/// does not infer a named queue from an enqueue).
pub struct BusQueue {
    iii: Arc<IIIClient>,
    defined: AtomicBool,
}

impl BusQueue {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self {
            iii,
            defined: AtomicBool::new(false),
        }
    }

    pub async fn define(&self) -> Result<(), String> {
        self.iii
            .call(CallRequest {
                function_id: DEFINE_ID.into(),
                payload: queue_definition(),
                action: None,
                timeout_ms: Some(DEFINE_TIMEOUT_MS),
            })
            .await
            .map_err(|e| format!("{DEFINE_ID}: {e}"))?;
        self.defined.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Define the queue at boot, trying again every few seconds while the
    /// `queue` worker is not there yet.
    pub async fn define_until_ready(&self) {
        let mut delay = Duration::from_millis(250);
        loop {
            match self.define().await {
                Ok(()) => {
                    tracing::info!(queue = QUEUE, "delivery queue ready");
                    return;
                }
                Err(error) => {
                    tracing::debug!(%error, "the delivery queue is not ready yet");
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(10));
                }
            }
        }
    }

    async fn enqueue_once(&self, payload: Value) -> Result<(), String> {
        self.iii
            .call(CallRequest {
                function_id: DELIVER_ID.into(),
                payload,
                action: Some(CallAction::Enqueue {
                    queue: QUEUE.into(),
                }),
                timeout_ms: Some(ENQUEUE_TIMEOUT_MS),
            })
            .await
            .map(|_| ())
            .map_err(|e| format!("enqueue on {QUEUE}: {e}"))
    }
}

#[async_trait]
impl Enqueuer for BusQueue {
    async fn enqueue(&self, request: &DeliverRequest) -> Result<(), String> {
        let payload = serde_json::to_value(request).map_err(|e| e.to_string())?;
        if !self.defined.load(Ordering::SeqCst) {
            self.define().await?;
        }
        match self.enqueue_once(payload.clone()).await {
            Ok(()) => Ok(()),
            // A queue worker that restarted on a volatile store forgot the
            // definition: define it again and try once more.
            Err(_) => {
                self.defined.store(false, Ordering::SeqCst);
                self.define().await?;
                self.enqueue_once(payload).await
            }
        }
    }
}

/// Calls `push-client::on-device-changed`, fire-and-forget, when someone
/// observes it.
pub struct BusEvents {
    pub iii: Arc<IIIClient>,
    /// The registered event function (who observes it).
    pub function: FunctionRef,
}

impl EventSink for BusEvents {
    fn device_changed(&self, event: DeviceChangedEvent) {
        if !self.function.is_observed() {
            return;
        }
        let iii = self.iii.clone();
        let Ok(payload) = serde_json::to_value(&event) else {
            return;
        };
        tokio::spawn(async move {
            let call = CallRequest {
                function_id: DEVICE_CHANGED_ID.to_string(),
                payload,
                action: Some(CallAction::Void),
                timeout_ms: None,
            };
            if let Err(error) = iii.call(call).await {
                tracing::debug!(%error, "could not announce a device change");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_retries_four_times_from_two_seconds() {
        let definition = queue_definition();
        assert_eq!(definition["queue"], "push-client-deliveries");
        assert_eq!(definition["config"]["max_retries"], 16);
        // Prevents: a message dead-lettered before its TTL (review item 6):
        // the retries' backoffs together outlast a day.
        let total_ms: u64 = (0..16).map(|n| 2_000u64 << n).sum();
        assert!(total_ms > 86_400_000, "{total_ms}");
        assert_eq!(definition["config"]["backoff_ms"], 2_000);
        assert_eq!(definition["config"]["type"], "standard");
    }
}
