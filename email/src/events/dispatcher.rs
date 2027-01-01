//! Turns a normalized `Event` into a call of `email::on-new-mail`. iii
//! delivers the call to every observer whose filters match it; the call does
//! not wait for their targets.

use async_trait::async_trait;
use iii_sdk::{CallAction, CallRequest, IIIClient};
use std::sync::Arc;
use std::time::Duration;

use super::Event;
use super::new_mail::{NewMailEvent, ON_NEW_MAIL_FN};

/// What became of one `email::on-new-mail` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// The call was handed to the SDK, which delivers it to the matching
    /// observers.
    Sent,
    /// Nothing observes `email::on-new-mail`: no call was made.
    Unobserved,
    /// This event could not be called: it did not serialize, or the SDK
    /// refused it.
    Failed,
}

#[async_trait]
pub trait EventDispatcher: Send + Sync {
    async fn dispatch(&self, event: Event) -> Delivery;

    /// Returns once observers that already exist are known, or soon after:
    /// a catch-up at a start waits for it, so it does not run before the
    /// engine has reported them.
    async fn observers_known(&self) {}

    /// Whether anything observes `email::on-new-mail` now: a listener that
    /// has to ask the server for new mail asks only then.
    fn observed(&self) -> bool {
        true
    }
}

/// How long a start's catch-up waits for the observers the engine reports
/// with the function's registration.
const OBSERVERS_WAIT: Duration = Duration::from_secs(2);

pub struct EngineDispatcher {
    iii: Arc<IIIClient>,
}

impl EngineDispatcher {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self { iii }
    }
}

#[async_trait]
impl EventDispatcher for EngineDispatcher {
    fn observed(&self) -> bool {
        self.iii.is_observed(ON_NEW_MAIL_FN)
    }

    async fn observers_known(&self) {
        // The engine sends the function's observers with its registration;
        // without any, the catch-up goes ahead after the wait.
        let deadline = tokio::time::Instant::now() + OBSERVERS_WAIT;
        while !self.observed() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn dispatch(&self, event: Event) -> Delivery {
        if !self.observed() {
            return Delivery::Unobserved;
        }
        let (account, folder, uid) = (event.account.clone(), event.folder.clone(), event.uid);
        let payload = match serde_json::to_value(NewMailEvent::from(event)) {
            Ok(payload) => payload,
            Err(e) => {
                tracing::warn!(
                    %account,
                    %folder,
                    uid,
                    error = %e,
                    "email::on-new-mail event did not serialize"
                );
                return Delivery::Failed;
            }
        };
        let request = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(ON_NEW_MAIL_FN, payload)
        };
        match self.iii.call(request).await {
            Ok(_) => Delivery::Sent,
            Err(e) => {
                tracing::warn!(
                    %account,
                    %folder,
                    uid,
                    error = %e,
                    "email::on-new-mail call failed"
                );
                Delivery::Failed
            }
        }
    }
}
