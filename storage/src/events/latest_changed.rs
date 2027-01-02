//! `storage::on-latest-changed`: the private function the worker calls when
//! what `storage::latestObjects` answers for a bucket changed.

use crate::latest::changes::Announce;
use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};

pub const ON_LATEST_CHANGED_FN: &str = "storage::on-latest-changed";

/// What an observer receives.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LatestChangedEvent {
    /// This call's id.
    pub event_id: String,
    /// The bucket whose newest files changed. It may be gone.
    pub bucket: String,
}

/// Registers the function: private, no args. An observer that follows one
/// bucket filters on `input.bucket`.
pub fn register(iii: &IIIClient) {
    iii.register_function(
        ON_LATEST_CHANGED_FN,
        RegisterFunction::new(|event: LatestChangedEvent| Ok::<_, Error>(event))
            .description(
                "Called when what storage::latestObjects answers for a bucket changed: a file \
                 written or deleted through this worker or told by the bucket's notifications \
                 source, a reading that found files or ended, or the bucket's configuration. At \
                 most once a second per bucket, the last change included. Every bucket has it, \
                 without a notifications source; what somebody else writes straight to a cloud \
                 bucket shows only once the bucket is read again. It says which bucket, not what \
                 changed: ask storage::latestObjects. Observe first, then ask once. Filter on \
                 input.bucket.",
            )
            .private(),
    );
}

/// Calls the function while something observes it.
pub struct EngineAnnouncer {
    iii: IIIClient,
    /// Makes every call's id its own, across restarts too.
    started: i64,
    calls: AtomicU64,
}

impl EngineAnnouncer {
    pub fn new(iii: IIIClient) -> Self {
        Self {
            iii,
            started: chrono::Utc::now().timestamp_millis(),
            calls: AtomicU64::new(0),
        }
    }
}

#[async_trait]
impl Announce for EngineAnnouncer {
    fn wanted(&self) -> bool {
        self.iii.is_observed(ON_LATEST_CHANGED_FN)
    }

    async fn announce(&self, bucket: String) {
        let call = self.calls.fetch_add(1, Ordering::Relaxed);
        let request = CallRequest {
            function_id: ON_LATEST_CHANGED_FN.to_string(),
            payload: json!({
                "event_id": format!("{bucket}@{}-{call}", self.started),
                "bucket": bucket,
            }),
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        if let Err(error) = self.iii.call(request).await {
            tracing::warn!(function_id = ON_LATEST_CHANGED_FN, error = %error, "call failed");
        }
    }
}
